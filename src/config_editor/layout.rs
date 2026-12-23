//! キーや見出しを消す・足すときに、まわりのコメントと空行を保つ処理。
//!
//! toml_edit は、キーや見出しの上にあるコメントと空行を、そのキー・見出しの前置き（`Decor` の
//! prefix）として持つ。行を消すと上のコメントまで消え、見出しを足すと、前の行のすぐ下に書いた
//! コメントより前に入る。どちらも、前置きを隣の行へ付け替えて防ぐ。
//!
//! 隣の行は表の入れ子ではなく文書の並びで決まり（`[agents.env]` の次が `[[scan]]` になる）、並びを
//! 返す API は toml_edit に無い。文書を文字列にして読み直し、位置（span）から求める。

use anyhow::{Context, Result, anyhow};
use std::ops::Range;
use toml_edit::{Document, DocumentMut, Item, Key, Table};

/// 文書の要素をたどる 1 段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Key(String),
    Index(usize),
}

/// `path` の要素を返す。`Item::get_mut` と違い、無いキーを作らない。
pub(super) fn find<'a>(root: &'a mut Item, path: &[Step]) -> Option<&'a mut Item> {
    path.iter().try_fold(root, |item, step| {
        match step {
            Step::Key(key) => item.as_table_like_mut()?.get_mut(key),
            Step::Index(index) => item.get_mut(*index),
        }
        .filter(|item| !item.is_none())
    })
}

/// 見出し、または「キー = 値」の 1 行。値が複数行に渡っていても 1 行と数える。
struct Row {
    path: Vec<Step>,
    header: bool,
    /// 前置き（前の行の直後から、この行の最初の文字まで）。
    lead: Range<usize>,
}

struct Layout {
    text: String,
    rows: Vec<Row>,
    /// 最後の行の終わり。ここから先は、どの行にも属さない文書の末尾になる。
    end: usize,
}

impl Layout {
    fn of(doc: &DocumentMut) -> Result<Self> {
        let text = doc.to_string();
        let mut found = Vec::new();
        {
            // エラーの全文は元の行（秘密の値を含み得る）を引用するので、理由だけを出す。
            let parsed = Document::parse(text.as_str())
                .map_err(|error| anyhow!("編集中の設定を読み直せません: {}", error.message()))?;
            collect(parsed.as_table(), &mut Vec::new(), &mut found);
        }
        found.sort_by_key(|(_, _, span)| span.start);
        let mut end = 0;
        let mut rows = Vec::with_capacity(found.len());
        for (path, header, span) in found {
            // `a.b = 1` の位置は最後のキー（`b`）を指すので、行の最初の文字まで戻る。
            let line = text[..span.start].rfind('\n').map_or(0, |at| at + 1);
            let indent = text[line..].find(|ch| ch != ' ' && ch != '\t').unwrap_or(0);
            let start = line + indent;
            rows.push(Row {
                path,
                header,
                lead: end.min(start)..start,
            });
            end = text[span.end..]
                .find('\n')
                .map_or(text.len(), |at| span.end + at + 1);
        }
        Ok(Self { text, rows, end })
    }

    /// `index` の行の前置き。最後の行より後ろなら、文書の末尾の残り。
    fn lead(&self, index: usize) -> &str {
        match self.rows.get(index) {
            Some(row) => &self.text[row.lead.clone()],
            None => &self.text[self.end..],
        }
    }

    /// `start` から続く、`path` の要素に含まれる行の次の番号。
    fn end_of(&self, path: &[Step], start: usize) -> usize {
        let inside = |row: &&Row| row.path.starts_with(path);
        start + self.rows[start..].iter().take_while(inside).count()
    }

    fn set_lead(&self, doc: &mut DocumentMut, index: usize, lead: String) -> Result<()> {
        let Some(row) = self.rows.get(index) else {
            doc.set_trailing(lead);
            return Ok(());
        };
        let root = doc.as_item_mut();
        let slot = if row.header {
            find(root, &row.path)
                .and_then(Item::as_table_mut)
                .map(|table| table.decor_mut().set_prefix(lead))
        } else if let Some((Step::Key(key), parents)) = row.path.split_last() {
            find(root, parents)
                .and_then(Item::as_table_mut)
                .and_then(|table| table.key_mut(key))
                .map(|mut key| key.leaf_decor_mut().set_prefix(lead))
        } else {
            None
        };
        slot.context("コメントの移動先が見つかりません")
    }
}

fn collect(table: &Table, path: &mut Vec<Step>, rows: &mut Vec<(Vec<Step>, bool, Range<usize>)>) {
    // 見出しの無い表（`[a.b]` だけがある `a` や、`a.b = 1` の `a`）も位置を持つので、位置の
    // 有無では見分けられない。
    if !path.is_empty()
        && !table.is_implicit()
        && !table.is_dotted()
        && let Some(span) = table.span()
    {
        rows.push((path.clone(), true, span));
    }
    for (key, item) in table.iter() {
        path.push(Step::Key(key.into()));
        match item {
            Item::Value(value) => {
                if let (Some(key), Some(value)) = (table.key(key).and_then(Key::span), value.span())
                {
                    rows.push((path.clone(), false, key.start..value.end));
                }
            }
            Item::Table(table) => collect(table, path, rows),
            Item::ArrayOfTables(tables) => {
                for (index, table) in tables.iter().enumerate() {
                    path.push(Step::Index(index));
                    collect(table, path, rows);
                    path.pop();
                }
            }
            Item::None => {}
        }
        path.pop();
    }
}

/// `path` の要素を消す前に呼び、その上にあるコメントを次の行（無ければ文書の末尾）へ渡す。
pub(super) fn hand_over_comments(doc: &mut DocumentMut, path: &[Step]) -> Result<()> {
    pin_order(doc.as_table_mut(), &mut 0);
    let layout = Layout::of(doc)?;
    let rows = &layout.rows;
    let inside = |row: &Row| row.path.starts_with(path);
    // 表を消すときは、定義の中に書かれたコメントも表の一部として消す。
    let table = rows.iter().any(|row| row.header && inside(row));
    let mut from = 0;
    // `[agents.env]` のような子の表は、親から離れた場所にも書ける。離れたまとまりごとに渡す。
    while let Some(offset) = rows[from..].iter().position(inside) {
        let start = from + offset;
        let end = layout.end_of(path, start);
        let mut lead = layout.lead(end).to_string();
        for index in (start..if table { start + 1 } else { end }).rev() {
            lead = join_leads(layout.lead(index), &lead, index == 0, end == rows.len());
        }
        layout.set_lead(doc, end, lead)?;
        from = end;
    }
    Ok(())
}

/// 編集画面で足した表に、今の並び順を持たせる。
///
/// 位置を持たない表は、たどる順で 1 つ前にある表に続けて書き出される。1 つ前の表が消えると、足した
/// 表が、上のコメントごと別の場所へ動いてしまう。
fn pin_order(table: &mut Table, last: &mut isize) {
    if !table.is_dotted() {
        *last = table.position().unwrap_or(*last);
        table.set_position(Some(*last));
    }
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => pin_order(table, last),
            Item::ArrayOfTables(tables) => {
                for table in tables.iter_mut() {
                    pin_order(table, last);
                }
            }
            _ => {}
        }
    }
}

/// `path` の表を足した後に呼び、前の行のすぐ下に書かれたコメントより後ろへ置き直す。
///
/// エージェントの定義の下に書いた説明（`# prompt = ...` など）は次の見出しの前置きなので、足した
/// 表がその前に入り、説明が新しい表のものに見えてしまう。前の行からすき間なく続き、空行で終わる
/// コメントは前の表のものとみなす。次の見出しまで続くコメントは、次の見出しの説明かもしれない
/// ので動かさない。
pub(super) fn place_after_comments(doc: &mut DocumentMut, path: &[Step]) -> Result<()> {
    let layout = Layout::of(doc)?;
    let added = |row: &Row| row.header && row.path.starts_with(path);
    let Some(start) = layout.rows.iter().position(added) else {
        return Ok(());
    };
    let end = layout.end_of(path, start);
    let below = layout.lead(end);
    let comments = below
        .split_inclusive('\n')
        .take_while(|line| line.trim_start().starts_with('#'))
        .map(str::len)
        .sum();
    let (comments, rest) = below.split_at(comments);
    let ends_with_blank = rest.trim_start_matches([' ', '\t']).starts_with('\n');
    if comments.is_empty() || !(ends_with_blank || end == layout.rows.len()) {
        return Ok(());
    }
    layout.set_lead(doc, end, rest.to_string())?;
    layout.set_lead(doc, start, format!("{}\n\n", comments.trim_end()))
}

/// 消した行の前置き `above` を、次の行の前置き `below` の前へつなぐ。
///
/// 境目の空行は多い方だけを残す。両方を残すと消すたびに空行が増え、文書の先頭（`first`）や末尾
/// （`last`）には、区切る相手の無い空行が残る。
pub(super) fn join_leads(above: &str, below: &str, first: bool, last: bool) -> String {
    let blank = |line: &&&str| line.ends_with('\n') && line.trim().is_empty();
    // 最後の改行より後ろは、消した行の字下げ。
    let above = &above[..above.rfind('\n').map_or(0, |at| at + 1)];
    let above: Vec<_> = above.split_inclusive('\n').collect();
    let below: Vec<_> = below.split_inclusive('\n').collect();
    let before = above.iter().rev().take_while(blank).count();
    let after = below.iter().take_while(blank).count();
    let comments = above[..above.len() - before].concat();
    let rest = below[after..].concat();
    let gap = if first && comments.is_empty() {
        0
    } else if last && rest.trim().is_empty() {
        after
    } else {
        before.max(after)
    };
    format!("{comments}{}{rest}", "\n".repeat(gap))
}
