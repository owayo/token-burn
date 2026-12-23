use anyhow::{Context, Result};
use colored::Colorize;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const DEFAULT_CONFIG: &str = r#"[settings]
parallelism = 3                    # 並列実行数
skip_within = "1d"                 # この期間以内に処理済みならスキップ（例: "7d", "24h", "1d12h"）
# report_dir = "~/Documents/token-burn"  # ログ出力先（デフォルト: ~/Documents/token-burn）
cleanup_after = "7d"               # この期間より古いレポートディレクトリを自動削除
limit = 10                         # 1回の実行で処理する最大ターゲット数
rate_limit_threshold = 95          # レート制限使用率がこの閾値(%)を超えたら自動停止
dedup_scope = "global"             # 処理済み判定の共有範囲: global(全エージェント横断) | provider(同じCLI同士) | agent(分離)
                                   # global/provider は skip_within 必須。--dedup-scope agent で実行ごとに解除できる
# resume_interrupted = true        # レート制限で中断した claude セッションを次回の実行で --resume して続きから処理する
                                   # --no-resume で実行ごとに無効化できる（--fresh でも再開しない）

[prompts]
default = "prompts/default.md"     # .md で終わる値はファイルパスとして読み込み
# default = "prompts/default.ja.md"
# resume = "prompts/resume.md"     # 中断セッションを再開するときの継続プロンプト（省略時は組み込みの既定文）

# ---- ai-usage 連携（任意） ----
# `ai-usage --json` と連携して、リセットまでの時間を実データから自動取得します。
# 有効化すると、各エージェントの reset_weekday/reset_time は fallback 用になります。
# [ai_usage]
# enabled = true
# command = ["ai-usage", "--json"]   # 連携コマンド（デフォルト: ["ai-usage", "--json"]）
# window = "weekly"                  # deadline 算出枠: weekly | five_hour | nearest
# fallback = "fixed"                 # 解決失敗時: fixed(曜日計算に戻す) | skip | error
# state_window = "weekly"            # 処理済みカットオフの枠: weekly | selected
#
# [[ai_usage.profiles]]
# name = "work"                                            # token-burn 内部の参照名
# profile = "Work"                                         # ai-usage --json の profile と照合
# env = { CLAUDE_CONFIG_DIR = "~/.config/claude-work" }    # このアカウントでの起動環境
#
# [[ai_usage.profiles]]
# name = "home"
# profile = "Home"
# env = { CLAUDE_CONFIG_DIR = "~/.config/claude-home" }

# ---- エージェント定義 ----

[[agents]]
name = "claude"
command = ["claude", "--dangerously-skip-permissions", "--model", "opus"]
# token-burn が -p / --verbose / --output-format stream-json /
# --include-partial-messages / --disallowedTools=AskUserQuestion を自動付与します
reset_weekday = "monday"           # リセット曜日
reset_time = "09:00"               # リセット時刻
timezone = "Asia/Tokyo"
# prompt = "prompts/test-coverage.md"  # エージェント固有プロンプト（省略時は [prompts].default を使用）
# ai-usage 連携する場合は provider と参照 profile を指定します:
# provider = "claude"                # ai-usage の (profile, provider) 照合に使用
# [agents.ai_usage]
# profiles = ["work", "home"]        # この agent を work/home の 2 アカウントに展開

[[agents]]
name = "codex"
command = ["codex", "exec", "--sandbox", "workspace-write", "-c", "model='gpt-5.3-codex'", "-c", "model_reasoning_effort='xhigh'"]
reset_weekday = "thursday"
reset_time = "09:00"
timezone = "Asia/Tokyo"
# prompt = "prompts/codex.md"

# ---- ディレクトリ自動スキャン設定（複数定義可） ----

[[scan]]
base_dirs = ["~/GitHub"]           # スキャン対象のベースディレクトリ
recursive = false                  # true: ネストされたサブディレクトリも再帰的に探索
username = "yourname"              # このユーザーのリポジトリのみ対象（remote URLで判定）
public_first = true                # 公開リポジトリを優先的に処理
exclude = []                       # 除外するディレクトリ名

# [[scan]]
# base_dirs = ["~/git"]
# username = "yourname"
# public_first = false

# ---- 個別ターゲット（任意、スキャン結果とマージ） ----

# [[targets]]
# directory = "~/GitHub/important-project"
# prompt = "prompts/test-coverage.md"

# defer = true を指定すると、そのターゲットは実行リストの末尾に回されます
# （sort_by_key による安定ソート、scan の Visibility 順や追加順は維持されます）
# [[targets]]
# directory = "~/GitHub/heavy-repo"
# prompt = "prompts/heavy-repo.md"
# defer = true
"#;

const DEFAULT_PROMPT: &str = r#"Thoroughly review the entire codebase of this project.

## Policy

**Only fix definite bugs.** Do not make changes based on speculation or stylistic preference.

## Review Perspectives

Analyze deeply from every perspective below:

### Correctness & Logic
- Off-by-one errors, missed boundary conditions
- Type mismatches, unintended behavior from implicit conversions
- Race conditions, potential deadlocks
- Unhandled nil/null/undefined paths

### Security
- Injection vulnerabilities (SQL, command, XSS)
- Authentication/authorization bypass possibilities
- Sensitive data exposure (logs, error messages)
- Unsafe deserialization

### Error Handling
- Swallowed exceptions/errors
- Paths that cause panics or crashes
- Resource leaks (files, connections, memory)

### Performance
- O(n^2) or worse complexity that can be improved
- N+1 queries
- Unnecessary memory allocations

### Test Coverage
- Identify critical logic/functions with no tests
- Find missing boundary, error-path, and edge-case tests
- Write and add the missing test cases

## Output Rules

1. For each issue found, explain why it is definitively a bug
2. Describe the specific reproduction condition or triggering scenario
3. Provide the fix
4. Do not fix "probably" or "might be" level issues — flag them as observations only
5. Do not suggest style changes or refactoring

## Documentation Update

After completing bug fixes and test additions, update documentation to reflect any changes.
Fix any gaps, omissions, or inaccuracies in existing documentation.

Target files:
- Update `AGENTS.md` when development steps, test commands, or project conventions change.
- `README.md` and other README variants (e.g., `README.ja.md`)
"#;

const DEFAULT_PROMPT_JA: &str = r#"このプロジェクトのコードベース全体を徹底的にレビューしてください。

## 方針

**確実なバグのみ修正する。** 推測や好みに基づく変更は行わない。

## レビュー観点

以下のすべての観点から、時間をかけて深く分析してください:

### 正確性・ロジック
- オフバイワンエラー、境界条件の見落とし
- 型の不整合、暗黙の型変換による意図しない挙動
- 競合状態、デッドロックの可能性
- nil/null/undefined の未処理パス

### セキュリティ
- インジェクション（SQL, コマンド, XSS）
- 認証・認可のバイパス可能性
- 機密情報の露出（ログ、エラーメッセージ）
- 安全でないデシリアライズ

### エラーハンドリング
- 握りつぶされている例外・エラー
- パニック/クラッシュを引き起こすパス
- リソースリーク（ファイル、コネクション、メモリ）

### パフォーマンス
- O(n²) 以上の計算量で改善可能なもの
- N+1 クエリ
- 不要なメモリアロケーション

### テストカバレッジ
- テストが存在しない重要なロジック・関数を特定する
- 境界値、異常系、エッジケースのテストが不足している箇所
- 不足しているテストケースを実際に追加する

## 出力ルール

1. 問題を発見したら、なぜそれがバグと断言できるのか根拠を示す
2. 再現条件または発生シナリオを具体的に説明する
3. 修正コードを提示する
4. 「おそらく」「かもしれない」レベルのものは修正せず、指摘のみに留める
5. スタイルの好みやリファクタリング提案は行わない

## ドキュメント更新

バグ修正・テスト追加の完了後、変更内容を反映してドキュメントを更新する。
ドキュメントに抜け・漏れ・誤りがあれば修正する。

対象ファイル:
- 開発手順、テスト方法、プロジェクトの規約が変わったら、該当する `AGENTS.md` を更新する。
- `README.md` およびその他の README（例: `README.ja.md`）
"#;

/// 雛形のプロンプトを置くディレクトリ。
///
/// 設定ファイルがシンボリックリンクなら、読み込む側（`Config::parse`）は `prompts/` を実体の
/// 隣で探す。リンクの置き場所に作ると、雛形のプロンプトを読めない。
fn prompts_dir(config_path: &Path) -> PathBuf {
    config_path
        .canonicalize()
        .unwrap_or_else(|_| config_path.to_path_buf())
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("prompts")
}

/// `init` が書くファイルとその内容。
fn files(config_path: &Path) -> [(PathBuf, &'static str); 3] {
    let prompts = prompts_dir(config_path);
    [
        (config_path.to_path_buf(), DEFAULT_CONFIG),
        (prompts.join("default.md"), DEFAULT_PROMPT),
        (prompts.join("default.ja.md"), DEFAULT_PROMPT_JA),
    ]
}

/// [`run_init`] が書くファイルを、何も書かずに表示する（`init --dry-run`）。
pub fn preview(config_path: &Path, force: bool) {
    for (path, _) in files(config_path) {
        let action = match (path.exists(), force) {
            (false, _) => "Would create:",
            (true, true) => "Would overwrite:",
            (true, false) => "Would ask before overwriting:",
        };
        println!("{} {}", action.yellow().bold(), path.display());
    }
}

pub fn run_init(config_path: &Path, force: bool) -> Result<()> {
    let prompts = prompts_dir(config_path);
    std::fs::create_dir_all(&prompts)
        .with_context(|| format!("Failed to create directory: {}", prompts.display()))?;
    for (path, content) in files(config_path) {
        write_file(&path, content, force)?;
    }

    println!();
    println!(
        "Edit {} to configure your settings.",
        config_path.display().to_string().cyan()
    );

    Ok(())
}

fn write_file(path: &Path, content: &str, force: bool) -> Result<()> {
    if path.exists() {
        if !force && !confirm_overwrite(path)? {
            println!("{} {} (skipped)", "Skip:".yellow(), path.display());
            return Ok(());
        }
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write: {}", path.display()))?;
        println!("{} {}", "Overwritten:".yellow().bold(), path.display());
    } else {
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write: {}", path.display()))?;
        println!("{} {}", "Created:".green().bold(), path.display());
    }
    Ok(())
}

fn confirm_overwrite(path: &Path) -> Result<bool> {
    eprint!(
        "File already exists at {}. Overwrite? [y/N]: ",
        path.display()
    );
    io::stderr().flush().context("Failed to flush stderr")?;

    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .context("Failed to read input")?;

    let input = input.trim().to_lowercase();
    Ok(input == "y" || input == "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn run_init_creates_config_and_prompts() {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        run_init(&config_path, false).expect("init should succeed");

        assert!(config_path.exists(), "config.toml が作成されるべき");
        assert!(
            tmp.path().join("prompts/default.md").exists(),
            "default.md が作成されるべき"
        );
        assert!(
            tmp.path().join("prompts/default.ja.md").exists(),
            "default.ja.md が作成されるべき"
        );

        // 設定ファイルの内容が有効な TOML であることを確認
        let content = std::fs::read_to_string(&config_path).unwrap();
        assert!(content.contains("[settings]"));
        assert!(content.contains("[[agents]]"));
    }

    #[test]
    fn default_config_is_valid_toml() {
        // DEFAULT_CONFIG が有効な TOML としてパースでき、Config 構造体にデシリアライズできることを確認
        let config: Result<crate::config::Config, _> = toml::from_str(DEFAULT_CONFIG);
        let config = config.expect("DEFAULT_CONFIG は有効な TOML であるべき");
        assert!(
            !config.agents.is_empty(),
            "エージェントが定義されているべき"
        );
        assert!(config.settings.parallelism > 0, "並列数が正の値であるべき");
    }

    #[test]
    fn default_prompts_are_not_empty() {
        // 組み込みプロンプトが空でないことを確認
        assert!(
            !DEFAULT_PROMPT.trim().is_empty(),
            "英語プロンプトが空であってはならない"
        );
        assert!(
            !DEFAULT_PROMPT_JA.trim().is_empty(),
            "日本語プロンプトが空であってはならない"
        );
    }

    #[test]
    fn default_prompts_update_agents_only() {
        for prompt in [DEFAULT_PROMPT, DEFAULT_PROMPT_JA] {
            assert!(prompt.contains("`AGENTS.md`"));
            assert!(!prompt.contains("CLAUDE.md"));
        }
    }

    #[test]
    fn run_init_overwrites_with_force() {
        let tmp = TempDir::new().unwrap();
        let config_path = tmp.path().join("config.toml");
        std::fs::write(&config_path, "original").unwrap();

        run_init(&config_path, true).expect("init with force should succeed");

        let content = std::fs::read_to_string(&config_path).unwrap();
        assert!(
            content.contains("[settings]"),
            "force=true では上書きされるべき"
        );
    }

    /// リンク先の設定を読んだときに `prompts/default.md` が見つかる場所へ書く。
    #[cfg(unix)]
    #[test]
    fn run_init_writes_prompts_next_to_the_linked_config() {
        let tmp = TempDir::new().unwrap();
        let (real, link) = (tmp.path().join("dotfiles"), tmp.path().join("config"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&link).unwrap();
        std::fs::write(real.join("token-burn.toml"), "").unwrap();
        let config_path = link.join("config.toml");
        std::os::unix::fs::symlink(real.join("token-burn.toml"), &config_path).unwrap();

        run_init(&config_path, true).unwrap();

        assert!(config_path.is_symlink(), "リンクを実ファイルで置き換えない");
        assert!(!link.join("prompts").exists());
        let config = crate::config::Config::load(&config_path).unwrap();
        assert_eq!(
            config.resolve_prompt(&config.prompts.default).unwrap(),
            DEFAULT_PROMPT.trim()
        );
    }
}
