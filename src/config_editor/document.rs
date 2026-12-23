use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value, value};

use super::Page;
use super::layout::{self, Step};
use super::schema::{Field, Kind, Section};
use super::values;

const STARTER: &str = r#"# Edit with: token-burn config
[settings]
parallelism = 3
limit = 10
rate_limit_threshold = 95
skip_within = "1d"
dedup_scope = "agent"

[prompts]
default = "Review this project, fix definite bugs, and add tests for the fixes."

[[agents]]
name = "claude"
provider = "claude"
command = ["claude", "--dangerously-skip-permissions", "--model", "opus"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"

[[scan]]
base_dirs = ["~/GitHub"]
recursive = false
public_first = true
"#;

pub(super) struct Draft {
    pub path: PathBuf,
    original: Option<String>,
    baseline: String,
    crlf: bool,
    pub doc: DocumentMut,
}

impl Draft {
    pub fn open(path: &Path) -> Result<Self> {
        // 既存のシンボリックリンクは辿る。原子的に置き換えてもリンク自体を残すため。
        let path = match fs::symlink_metadata(path) {
            Ok(_) => path
                .canonicalize()
                .context("設定ファイルの実体を解決できません")?,
            Err(error) if error.kind() == ErrorKind::NotFound => std::path::absolute(path)?,
            Err(error) => return Err(error).context("設定ファイルを確認できません"),
        };
        let original = read_optional(&path)?;
        let crlf = original
            .as_ref()
            .is_some_and(|text| text.contains("\r\n") && !text.replace("\r\n", "").contains('\n'));
        let text = original.as_deref().unwrap_or(STARTER);
        let doc = text.parse::<DocumentMut>().map_err(|error| {
            // 元の行は引用しない（パスワードを含み得る）。代わりにファイル名と行・列で位置を
            // 示す（`Config::parse` と同じ）。位置が無いと、大きな設定のどこが壊れているのかを
            // 探せなかった。
            anyhow::anyhow!(
                "設定の TOML を読めません: {}{}: {}",
                path.display(),
                crate::config::toml_error_location(text, error.span()),
                error.message()
            )
        })?;
        let baseline = doc.to_string();
        Ok(Self {
            path,
            original,
            baseline,
            crlf,
            doc,
        })
    }

    pub fn is_new(&self) -> bool {
        self.original.is_none()
    }
    pub fn dirty(&self) -> bool {
        self.is_new() || self.baseline != self.doc.to_string()
    }

    fn root(&self, section: Section) -> Option<&Item> {
        let root = self.doc.get(section.key())?;
        if section == Section::Profiles {
            root.get("profiles")
        } else {
            Some(root)
        }
    }

    pub fn count(&self, section: Section) -> usize {
        self.root(section).map_or(0, |item| {
            item.as_array_of_tables()
                .map(ArrayOfTables::len)
                .or_else(|| item.as_array().map(Array::len))
                .unwrap_or(0)
        })
    }

    fn group(&self, page: Page) -> Option<&Item> {
        let item = self.root(page.section)?;
        if let Some(index) = page.index {
            item.get(index)
        } else {
            Some(item)
        }
    }

    fn item(&self, page: Page, key: &str) -> Option<&Item> {
        let mut item = self.group(page)?;
        for key in key.split('.') {
            item = item.get(key)?;
        }
        Some(item)
    }

    pub fn name(&self, page: Page) -> String {
        let key = match page.section {
            Section::Agents | Section::Profiles => "name",
            Section::Scan => "base_dirs",
            Section::Targets => "directory",
            _ => return page.section.title().into(),
        };
        let name = self
            .item(page, key)
            .and_then(|item| {
                item.as_str().map(str::to_string).or_else(|| {
                    item.as_array()
                        .and_then(|items| items.get(0))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            })
            .unwrap_or_else(|| "未設定".into());
        format!("{}: {name}", page.section.title())
    }

    pub fn profile_options(&self) -> Vec<(String, String)> {
        (0..self.count(Section::Profiles))
            .filter_map(|index| {
                let page = Page {
                    section: Section::Profiles,
                    index: Some(index),
                };
                let name = self.item(page, "name")?.as_str()?;
                let profile = self
                    .item(page, "profile")
                    .and_then(Item::as_str)
                    .unwrap_or("");
                Some((name.into(), format!("{name} ({profile})")))
            })
            .collect()
    }

    pub fn input(&self, page: Page, field: Field) -> Result<String> {
        let item = self.item(page, field.key);
        Ok(match field.kind {
            Kind::Number(_, _, default) => item
                .and_then(Item::as_integer)
                .map(|value| value.to_string())
                .unwrap_or(default.into()),
            Kind::Bool(default) => item.and_then(Item::as_bool).unwrap_or(default).to_string(),
            Kind::Choice(_, default) => item.and_then(Item::as_str).unwrap_or(default).into(),
            Kind::Lines | Kind::Profiles => {
                let defaults = if page.section == Section::Usage && field.key == "command" {
                    vec!["ai-usage".into(), "--json".into()]
                } else {
                    Vec::new()
                };
                let lines = item
                    .and_then(Item::as_array)
                    .map(|array| {
                        array
                            .iter()
                            .map(|value| shown(field.kind, &values::text(value)))
                            .collect()
                    })
                    .unwrap_or(defaults);
                lines_text(&lines)
            }
            Kind::Env => item
                .and_then(Item::as_table_like)
                .map(|table| {
                    table
                        .iter()
                        .map(|(key, value)| {
                            let value = match value.as_str() {
                                Some(text) => values::string(&shown(field.kind, text)).to_string(),
                                None => value
                                    .clone()
                                    .into_value()
                                    .map(|value| values::text(&value))
                                    .unwrap_or_default(),
                            };
                            format!("{} = {value}", toml_edit::Key::new(key))
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
            _ => shown(field.kind, item.and_then(Item::as_str).unwrap_or("")),
        })
    }

    pub fn display(&self, page: Page, field: Field) -> String {
        if self.item(page, field.key).is_none() && field.optional {
            return match field.key {
                "skip_within" => "未設定（前回リセット以降）".into(),
                "report_dir" => "未設定（~/Documents/token-burn）".into(),
                "cleanup_after" => "未設定（7d）".into(),
                "provider" => "未設定（コマンドから判定）".into(),
                "codex_output" => "未設定（auto）".into(),
                "ai_usage.profiles" => "未設定（固定スケジュール）".into(),
                "ai_usage.window" | "ai_usage.fallback" => {
                    let key = field.key.trim_start_matches("ai_usage.");
                    let default = if key == "window" { "weekly" } else { "fixed" };
                    let value = self
                        .doc
                        .get("ai_usage")
                        .and_then(|item| item.get(key))
                        .and_then(Item::as_str)
                        .unwrap_or(default);
                    format!("共通設定を使用（{value}）")
                }
                "env" => "未設定（起動元の環境を継承）".into(),
                "username" => "未設定（絞り込みなし）".into(),
                "exclude" => "未設定（除外なし）".into(),
                "prompt" => "未設定（共通・エージェントの指示を使用）".into(),
                "resume" => "未設定（組み込みの継続指示）".into(),
                _ => "未設定".into(),
            };
        }
        let text = self.input(page, field).unwrap_or_default();
        let item = self.item(page, field.key);
        // 必須なのに値が無く、読み込み側の既定値も無い。このままでは保存できないので、空欄や仮の値で
        // 設定済みに見せない。
        if item.is_none() && text.is_empty() {
            return "未設定（必須）".into();
        }
        match field.kind {
            Kind::Bool(_) => if text == "true" { "オン" } else { "オフ" }.into(),
            Kind::Env => {
                // 欄の行数で数えない。値が改行を含むこともある。
                let count = item
                    .and_then(Item::as_table_like)
                    .map_or(0, |table| table.len());
                format!("{count} 個の変数（Enter で編集）")
            }
            Kind::Lines if field.key == "command" => match item.and_then(Item::as_array) {
                Some(array) => crate::display::format_command(
                    &array.iter().map(values::text).collect::<Vec<_>>(),
                ),
                // 省略時に既定のコマンドを使うのは ai-usage の command だけ。エージェントの
                // command が配列でない（文字列で書いた等）ときに `ai-usage --json` と出ていた。
                None if page.section == Section::Usage && item.is_none() => {
                    "ai-usage --json".into()
                }
                None => item
                    .and_then(Item::as_str)
                    .map_or_else(|| "未設定".into(), str::to_string),
            },
            _ => text.replace('\n', " / "),
        }
    }

    pub fn set(&mut self, page: Page, field: Field, text: Option<&str>) -> Result<()> {
        // 値が変わらなければ書かずに戻る。Enter だけ押したときも元の書式が保たれる。
        let item = self.item(page, field.key);
        let unchanged = match text {
            Some(text) => {
                item.is_some_and(|item| match field.kind {
                    Kind::Number(..) => item.is_integer(),
                    Kind::Bool(_) => item.is_bool(),
                    Kind::Lines | Kind::Profiles => item.is_array(),
                    Kind::Env => item.is_table_like(),
                    _ => item.is_str(),
                }) && text == self.input(page, field)?
            }
            None => item.is_none(),
        };
        // 一覧は、値へ直す前に比べる。文字列でない要素も表記のまま欄に出すので、直してからでは、
        // 開いて適用しただけで型が変わる（環境変数では、直すこと自体が失敗する）。空の必須項目は、
        // 変えていなくても下の検査で知らせる。
        let list = matches!(field.kind, Kind::Lines | Kind::Profiles | Kind::Env);
        if unchanged && list && text.is_some_and(|text| !text.is_empty()) {
            return Ok(());
        }
        let change = parse_change(field, text)?;
        if unchanged {
            return Ok(());
        }

        let old_name = if page.section == Section::Profiles && field.key == "name" {
            self.item(page, "name")
                .and_then(Item::as_str)
                .map(str::to_string)
        } else {
            None
        };
        if let (Some(old), Some(new)) = (old_name.as_deref(), text) {
            ensure!(
                !self
                    .profile_options()
                    .iter()
                    .any(|(name, _)| name == new && name != old),
                "同じ参照名のプロファイルが既にあります"
            );
        }
        let path = field_path(page, field.key);
        match change {
            Change::Clear => self.clear(&path)?,
            Change::Value(value) => self.put(&path, value)?,
            Change::Lines(lines) => match self.find(&path).and_then(Item::as_array_mut) {
                Some(array) => {
                    values::update_array(array, &lines, |text| shown(field.kind, text));
                }
                None => {
                    let array = lines.iter().map(|line| values::string(line)).collect();
                    self.put(&path, Value::Array(array))?;
                }
            },
            Change::Variables(variables) => self.update_variables(&path, &variables)?,
        }
        if let (Some(old), Some(new)) = (old_name, text) {
            self.rename_references(&old, new);
        }
        Ok(())
    }

    fn find(&mut self, path: &[Step]) -> Option<&mut Item> {
        layout::find(self.doc.as_item_mut(), path)
    }

    /// `path` へ値を書く。途中の表が無ければ作る。
    fn put(&mut self, path: &[Step], value: Value) -> Result<()> {
        if let Some(item) = self.find(path) {
            // 既存のキーに `insert` を使うと、キー側の書式（そのキーの上にあるコメント行・空行・
            // 字下げ）が作り直されて消える（toml_edit 0.25 の `Key::fmt`）。雛形の説明コメントが、
            // 値を 1 つ編集して保存しただけで消えていた。値だけを差し替え、行末のコメント（値側の
            // 書式）も引き継ぐ。表で書かれた項目は書き直しが要るので、消してから書く。
            if let Some(slot) = item.as_value_mut() {
                values::replace(slot, value);
                return Ok(());
            }
            self.clear(path)?;
        }
        let Some((Step::Key(key), parents)) = path.split_last() else {
            bail!("編集対象がありません");
        };
        let added = self.create_tables(parents)?;
        self.insert(parents, key, Item::Value(value))?;
        if let Some(depth) = added {
            layout::place_after_comments(&mut self.doc, &path[..depth])?;
        }
        Ok(())
    }

    /// `path` までの表のうち、無いものを作る。作ったときは、一番外側の表が何段目かを返す。
    fn create_tables(&mut self, path: &[Step]) -> Result<Option<usize>> {
        let mut added = None;
        for depth in 1..=path.len() {
            if self.find(&path[..depth]).is_some() {
                continue;
            }
            let Some((Step::Key(key), parents)) = path[..depth].split_last() else {
                bail!("編集対象がありません");
            };
            let mut table = Table::new();
            // 入れ子の表は、中の値を解除したら見出しも残らないようにする。
            table.set_implicit(depth > 1);
            self.insert(parents, key, Item::Table(table))?;
            added = added.or(Some(depth));
        }
        Ok(added)
    }

    /// `parents` の表へ、まだ無いキーを足す。
    fn insert(&mut self, parents: &[Step], key: &str, item: Item) -> Result<()> {
        let parent = self.find(parents).context("編集対象がありません")?;
        if let Some(table) = parent.as_inline_table_mut() {
            // インラインの親（`agents = [ { ... }, ]` の要素や `ai_usage = { ... }`）の中に、表
            // （`[...]`）や表の配列（`[[...]]`）は置けない。置くと、文書を文字列にするときに
            // toml_edit が panic するか、足した表が保存されずに消える。インラインの値に直して足す。
            if let Ok(value) = item.into_value() {
                values::insert_key(table, key, value);
            }
        } else {
            parent
                .as_table_mut()
                .context("編集対象がテーブルではありません")?
                .insert(key, item);
        }
        Ok(())
    }

    /// `path` の項目を消す。上にあるコメントは、次の行へ渡して残す。
    fn clear(&mut self, mut path: &[Step]) -> Result<()> {
        // 編集画面が作った入れ子の表は、中の値が無くなると見出しも書き出されない。見出しの上の
        // コメントまで消えないよう、表ごと消す。
        while let Some((_, parent)) = path.split_last()
            && !parent.is_empty()
            && self
                .find(parent)
                .and_then(Item::as_table_mut)
                .is_some_and(|table| table.is_implicit() && table.len() == 1)
        {
            path = parent;
        }
        let missing = "削除する対象がありません";
        self.find(path).context(missing)?;
        let (last, parents) = path.split_last().context(missing)?;
        match (last, self.find(parents)) {
            (Step::Key(key), Some(Item::Value(Value::InlineTable(table)))) => {
                values::remove_key(table, key);
            }
            (Step::Index(index), Some(Item::Value(Value::Array(array)))) => {
                values::remove_element(array, *index);
            }
            _ => {
                layout::hand_over_comments(&mut self.doc, path)?;
                match (last, self.find(parents)) {
                    (Step::Key(key), Some(Item::Table(table))) => {
                        table.remove(key);
                    }
                    (Step::Index(index), Some(Item::ArrayOfTables(tables))) => {
                        tables.remove(*index);
                    }
                    _ => bail!(missing),
                }
            }
        }
        Ok(())
    }

    /// 環境変数を `variables` に合わせる。変わらない変数は、表記も並びも残す。
    fn update_variables(
        &mut self,
        path: &[Step],
        variables: &BTreeMap<String, String>,
    ) -> Result<()> {
        let Some(table) = self.find(path).and_then(|item| item.as_table_like()) else {
            let mut table = InlineTable::new();
            for (key, value) in variables {
                table.insert(key, values::string(value));
            }
            return self.put(path, Value::InlineTable(table));
        };
        let current: BTreeMap<String, Option<String>> = table
            .iter()
            .map(|(key, item)| {
                let text = item.as_str().map(|text| shown(Kind::Env, text));
                (key.into(), text)
            })
            .collect();
        let variable = |key: &str| [path, &[Step::Key(key.into())]].concat();
        // 名前を変えただけの変数の説明が表の中に残るよう、足してから消す。
        for (key, value) in variables {
            if current.get(key).and_then(Option::as_ref) != Some(value) {
                self.put(&variable(key), values::string(value))?;
            }
        }
        for key in current.keys().filter(|key| !variables.contains_key(*key)) {
            self.clear(&variable(key))?;
        }
        Ok(())
    }

    fn rename_references(&mut self, old: &str, new: &str) {
        for index in 0..self.count(Section::Agents) {
            let agent = Page {
                section: Section::Agents,
                index: Some(index),
            };
            // `Item::get_mut` は無いキーを作る（`ai_usage` を持たないエージェントに `ai_usage = {}`
            // が書かれていた）。`find` は作らずにたどる。
            let path = field_path(agent, "ai_usage.profiles");
            if let Some(names) = self.find(&path).and_then(Item::as_array_mut) {
                for name in names.iter_mut().filter(|name| name.as_str() == Some(old)) {
                    values::replace(name, values::string(new));
                }
            }
        }
    }

    pub fn add(&mut self, section: Section, preset: &str) -> Result<usize> {
        ensure!(section.repeated(), "このセクションは追加できません");
        let mut table = Table::new();
        match section {
            Section::Agents => {
                let existing: Vec<_> = (0..self.count(section))
                    .filter_map(|index| {
                        self.item(
                            Page {
                                section,
                                index: Some(index),
                            },
                            "name",
                        )
                        .and_then(Item::as_str)
                    })
                    .collect();
                let mut name = preset.to_string();
                let mut suffix = 2;
                while existing.contains(&name.as_str()) {
                    name = format!("{preset}-{suffix}");
                    suffix += 1;
                }
                table.insert("name", value(name));
                let args: &[&str] = match preset {
                    "claude" => &[
                        "claude",
                        "--dangerously-skip-permissions",
                        "--model",
                        "opus",
                    ],
                    "codex" => &["codex", "exec", "--sandbox", "workspace-write"],
                    _ => &["my-agent"],
                };
                if preset != "custom" {
                    table.insert("provider", value(preset));
                }
                table.insert(
                    "command",
                    Item::Value(Value::Array(args.iter().copied().collect())),
                );
                table.insert("reset_weekday", value("monday"));
                table.insert("reset_time", value("09:00"));
                table.insert("timezone", value("UTC"));
            }
            Section::Scan => {
                table.insert(
                    "base_dirs",
                    Item::Value(Value::Array(["~/GitHub"].into_iter().collect())),
                );
                table.insert("recursive", value(false));
                table.insert("public_first", value(true));
            }
            Section::Targets => {
                table.insert("directory", value("~/GitHub/my-project"));
            }
            Section::Profiles => {
                let existing = self.profile_options();
                let mut name = "work".to_string();
                let mut suffix = 2;
                while existing.iter().any(|(value, _)| *value == name) {
                    name = format!("work-{suffix}");
                    suffix += 1;
                }
                table.insert("name", value(name));
                table.insert("profile", value("Work"));
            }
            _ => unreachable!(),
        }
        let mut path = page_path(Page {
            section,
            index: None,
        });
        let mut added = None;
        if let Some((Step::Key(key), parents)) = path.split_last() {
            added = self.create_tables(parents)?;
            if self.find(&path).is_none() {
                self.insert(parents, key, Item::ArrayOfTables(ArrayOfTables::new()))?;
            }
        }
        let index = self.count(section);
        match self.find(&path) {
            Some(Item::ArrayOfTables(tables)) => tables.push(table),
            Some(Item::Value(Value::Array(array))) => {
                values::push_element(array, Value::InlineTable(table.into_inline_table()));
            }
            _ => bail!("追加先がテーブルの配列ではありません"),
        }
        path.push(Step::Index(index));
        let depth = added.unwrap_or(path.len());
        layout::place_after_comments(&mut self.doc, &path[..depth])?;
        Ok(index)
    }

    pub fn remove(&mut self, page: Page) -> Result<()> {
        ensure!(page.index.is_some(), "削除する対象がありません");
        if page.section == Section::Profiles {
            let name = self.item(page, "name").and_then(Item::as_str).unwrap_or("");
            for index in 0..self.count(Section::Agents) {
                let agent = Page {
                    section: Section::Agents,
                    index: Some(index),
                };
                if self
                    .item(agent, "ai_usage.profiles")
                    .and_then(Item::as_array)
                    .is_some_and(|values| values.iter().any(|value| value.as_str() == Some(name)))
                {
                    bail!(
                        "このプロファイルはエージェントが参照しています。先に選択を解除してください。"
                    );
                }
            }
        }
        self.clear(&page_path(page))
    }

    pub fn validate(&self) -> Result<()> {
        crate::config::Config::parse(&self.doc.to_string(), &self.path)?;
        Ok(())
    }

    pub fn changes(&self) -> Vec<String> {
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        if let Some(original) = &self.original
            && let Ok(value) = toml::from_str::<toml::Value>(original)
        {
            flatten("", &value, &mut before);
        }
        if let Ok(value) = toml::from_str::<toml::Value>(&self.doc.to_string()) {
            flatten("", &value, &mut after);
        }
        let keys: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
        keys.into_iter()
            .filter_map(|key| {
                let old = before.get(key);
                let new = after.get(key);
                (old != new).then(|| {
                    format!(
                        "{key}: {} → {}",
                        old.map(|value| preview(key, value))
                            .unwrap_or_else(|| "未設定".into()),
                        new.map(|value| preview(key, value))
                            .unwrap_or_else(|| "削除".into())
                    )
                })
            })
            .collect()
    }

    pub fn save(&mut self) -> Result<Option<PathBuf>> {
        self.validate()?;
        let parent = self.path.parent().context("保存先がありません")?;
        fs::create_dir_all(parent)?;
        let name = self
            .path
            .file_name()
            .context("ファイル名がありません")?
            .to_string_lossy();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(parent.join(format!(".{name}.lock")))?;
        lock.try_lock_exclusive()
            .context("別の設定画面が保存中です。もう一度保存してください")?;
        ensure!(
            !fs::symlink_metadata(&self.path).is_ok_and(|meta| meta.file_type().is_symlink()),
            "保存先が外部でシンボリックリンクに変わりました。開き直してください"
        );
        ensure!(
            read_optional(&self.path)? == self.original,
            "設定が外部で変更されました。上書きせず中止しました。画面を開き直してください"
        );
        let permissions = fs::metadata(&self.path).ok().map(|meta| meta.permissions());
        let backup = if let Some(original) = &self.original {
            let mut backup = tempfile::Builder::new()
                .prefix(&format!("{name}.bak."))
                .tempfile_in(parent)?;
            backup.write_all(original.as_bytes())?;
            backup.as_file().sync_all()?;
            Some(backup.keep().context("バックアップを保存できません")?.1)
        } else {
            None
        };
        let content = if self.crlf {
            self.doc
                .to_string()
                .replace("\r\n", "\n")
                .replace('\n', "\r\n")
        } else {
            self.doc.to_string()
        };
        let mut pending = tempfile::Builder::new()
            .prefix(&format!(".{name}.tmp."))
            .tempfile_in(parent)?;
        if let Some(permissions) = permissions {
            pending.as_file().set_permissions(permissions)?;
        }
        pending.write_all(content.as_bytes())?;
        pending.as_file().sync_all()?;
        pending
            .persist(&self.path)
            .context("設定ファイルを置き換えられません")?;
        self.original = Some(content);
        self.baseline = self.doc.to_string();
        Ok(backup)
    }
}

/// 欄の内容から決まる、文書への変更。
enum Change {
    Clear,
    Value(Value),
    Lines(Vec<String>),
    Variables(BTreeMap<String, String>),
}

fn parse_change(field: Field, text: Option<&str>) -> Result<Change> {
    let Some(text) = text else {
        ensure!(field.optional, "必須項目は削除できません");
        return Ok(Change::Clear);
    };
    if text.is_empty() && field.optional {
        return Ok(Change::Clear);
    }
    Ok(match field.kind {
        Kind::Number(min, max, _) => {
            let number: i64 = text.trim().parse().context("整数を入力してください")?;
            ensure!(
                (min..=max).contains(&number),
                "{min}〜{max} の範囲で指定してください"
            );
            Change::Value(number.into())
        }
        Kind::Bool(_) => Change::Value(text.parse::<bool>()?.into()),
        Kind::Lines | Kind::Profiles => {
            let lines = parse_lines(text)?;
            ensure!(
                field.optional || !lines.is_empty(),
                "1 つ以上の要素を指定してください"
            );
            Change::Lines(lines)
        }
        Kind::Env => Change::Variables(toml::from_str(text).map_err(|error| {
            anyhow::anyhow!("環境変数は KEY = \"value\" の形式です: {}", error.message())
        })?),
        _ => {
            ensure!(
                field.optional || !text.trim().is_empty(),
                "空にはできません"
            );
            Change::Value(match field.kind {
                // 本文は、改行をそのまま書いた方が読みやすい。
                Kind::Prompt => text.into(),
                _ => values::string(text),
            })
        }
    })
}

/// 値の文字列を、欄に出す形にする。
fn shown(kind: Kind, text: &str) -> String {
    match kind {
        // プロファイルの参照は、登録した名前と 1 文字も違わないことが要る。
        Kind::Profiles => text.into(),
        // CRLF の設定では、複数行文字列の改行が `\r\n` のまま値に入っている。`\r` を残すと、編集して
        // 保存するたびに `\r` が 1 つずつ増える。
        _ => text.replace("\r\n", "\n"),
    }
}

/// ページが表す表の位置。
fn page_path(page: Page) -> Vec<Step> {
    let mut path = vec![Step::Key(page.section.key().into())];
    if page.section == Section::Profiles {
        path.push(Step::Key("profiles".into()));
    }
    path.extend(page.index.map(Step::Index));
    path
}

fn field_path(page: Page, key: &str) -> Vec<Step> {
    let mut path = page_path(page);
    path.extend(key.split('.').map(|key| Step::Key(key.into())));
    path
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| format!("設定を読み取れません: {}", path.display()))
        }
    }
}

fn flatten(prefix: &str, value: &toml::Value, output: &mut BTreeMap<String, toml::Value>) {
    match value {
        toml::Value::Table(table) => {
            for (key, value) in table {
                flatten(
                    &if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    },
                    value,
                    output,
                );
            }
        }
        toml::Value::Array(values) if values.iter().any(toml::Value::is_table) => {
            for (index, value) in values.iter().enumerate() {
                flatten(&format!("{prefix}[{}]", index + 1), value, output);
            }
        }
        _ => {
            output.insert(prefix.into(), value.clone());
        }
    }
}

fn preview(key: &str, value: &toml::Value) -> String {
    if key.contains(".env.") {
        "<非表示>".into()
    } else if key.ends_with(".command") {
        value
            .as_array()
            .map(|values| {
                crate::display::format_command(
                    &values
                        .iter()
                        .map(|value| match value.as_str() {
                            Some(text) => text.to_string(),
                            None => value.to_string(),
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_else(|| "<コマンド>".into())
    } else {
        value.to_string().replace('\n', " ")
    }
}

pub(super) fn lines_text(values: &[String]) -> String {
    values
        .iter()
        .map(|text| {
            if text.is_empty() || text.contains(['\r', '\n']) || text.starts_with('"') {
                serde_json::to_string(text).unwrap()
            } else {
                text.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn parse_lines(text: &str) -> Result<Vec<String>> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            if line.starts_with('"') {
                serde_json::from_str(line)
                    .context("ダブルクォートで始まる要素は JSON 文字列で指定してください")
            } else {
                Ok(line.into())
            }
        })
        .collect()
}
