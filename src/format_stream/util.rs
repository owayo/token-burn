//! 表示整形に使う小さなヘルパー群。
//! 文字列の切り詰め・制御文字の除去・数値整形・時刻整形など、副作用のない純粋関数のみを置く。

use std::borrow::Cow;
use std::iter::Peekable;
use std::str::Chars;

/// 端末へ出す前に、エスケープシーケンスと制御文字を取り除く。
///
/// codex のイベントにはコマンド出力（`aggregated_output`）やエージェントの文章がそのまま
/// 入り、claude の stream-json にもツールの出力（Bash の stdout・MCP や WebFetch の結果）が
/// 入る。色付きの出力や画面制御を素通しすると、ペインの表示が崩れたり、画面や tmux の
/// スクロールバックを消されたり、OSC でペインのタイトルやクリップボードを書き換えられたりする。
/// format-codex と format-stream で共通に使う。
///
/// - CSI（`ESC [ ...`）・OSC などの文字列型（`ESC ] ...` / `ESC P` / `ESC X` / `ESC ^` /
///   `ESC _`、BEL か ST で終わる）・その他の ESC 列（`ESC (B` のような文字集合の指定を含む）を除く
/// - 改行は LF に揃えて残す（CRLF も単独の CR も LF にする）。タブも残す
/// - それ以外の C0 制御文字・DEL・C1 制御文字は捨てる
pub(crate) fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => skip_escape(&mut chars),
            '\r' => {
                // CRLF は LF 1 つにする。単独の CR も行の区切りとして扱う。
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// ESC の直後から、エスケープシーケンスの残りを読み飛ばす。
///
/// 形が崩れたシーケンスでは、表示すべき文字まで食べないよう途中で止める（例えば CSI の
/// 途中に日本語が来たら、そこから先は通常の文字として残す）。整形器の [`sanitize`] と、
/// 実行後のログからエスケープシーケンスを除く `executor::util::strip_ansi` の両方が使う。
pub(crate) fn skip_escape(chars: &mut Peekable<Chars<'_>>) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            // パラメータ（0x30-0x3F）と中間バイト（0x20-0x2F）の後に終端バイト（0x40-0x7E）。
            while let Some(&ch) = chars.peek() {
                if ('\x20'..='\x3f').contains(&ch) {
                    chars.next();
                    continue;
                }
                if ('\x40'..='\x7e').contains(&ch) {
                    chars.next();
                }
                break;
            }
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            chars.next();
            // 文字列型は BEL か ST（ESC \）で終わる。ESC は消費せずに抜け、呼び出し側で
            // 次のシーケンス（ST なら `ESC \` の 2 文字）として読ませる。閉じていない
            // 文字列が以降の行まで食べないよう、改行でも止める。
            while let Some(&ch) = chars.peek() {
                match ch {
                    '\x07' => {
                        chars.next();
                        break;
                    }
                    '\x1b' | '\n' => break,
                    _ => {
                        chars.next();
                    }
                }
            }
        }
        Some(_) => {
            // 中間バイト（0x20-0x2F）の後に終端バイト（0x30-0x7E）。中間バイトが無ければ
            // `ESC =` / `ESC M` のような 2 文字の列。`ESC (B` は `(` が中間バイトで、終端の
            // `B` まで読み飛ばさないと `B` が文字として漏れる。
            while let Some(&ch) = chars.peek() {
                if ('\x20'..='\x2f').contains(&ch) {
                    chars.next();
                } else {
                    break;
                }
            }
            if let Some(&ch) = chars.peek()
                && ('\x30'..='\x7e').contains(&ch)
            {
                chars.next();
            }
        }
        None => {}
    }
}

/// 改行・タブ以外の制御文字（ESC・C1・CR など）を含むか。含まなければ除去の処理を省ける。
fn has_terminal_controls(s: &str) -> bool {
    s.chars()
        .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
}

/// 改行を残したまま端末へ書く本文（テキストのデルタ・差分の行・JSON 以外の行など）から、
/// エスケープシーケンスと制御文字を取り除く（[`sanitize`]）。
///
/// ストリームの本文は断片に分かれて届くので、CR は LF にせず捨てる。断片の境目で `\r\n` が
/// 割れると、`\r` と `\n` がそれぞれ改行になって空行ができるため。エスケープシーケンスが
/// 断片をまたいだ場合も、ESC は必ず捨てるので端末の操作にはならない（残りの `[31m` などが
/// 文字として見えるだけ）。
pub(crate) fn sanitize_fragment(s: &str) -> Cow<'_, str> {
    if !has_terminal_controls(s) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(sanitize(&s.replace('\r', "")))
}

pub(crate) fn first_string<'a>(value: &'a serde_json::Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[*key].as_str())
        .unwrap_or("")
}

/// キー順に走査し、最初に見つかった「空でない」文字列を返す。
///
/// `first_string` は値が文字列でありさえすれば空文字でも確定するため、
/// 実データのように候補キーが全て常設されている payload では 2 番目以降の
/// フォールバックへ到達できない。例えば hook イベントは `output` / `stdout` /
/// `stderr` を常に持ち、失敗時は stderr にだけ内容が入るが、`output: ""` が
/// 先に採用されて診断が丸ごと落ちていた。
pub(crate) fn first_non_empty_string<'a>(value: &'a serde_json::Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[*key].as_str().filter(|s| !s.trim().is_empty()))
        .unwrap_or("")
}

/// 空白の並びを 1 つに畳んで 1 行にし、`max` 文字に切り詰める。
///
/// エスケープシーケンスは畳む前に除く。閉じていない OSC などは改行で終わるとみなすので
/// （[`skip_escape`]）、改行を先に空白へ変えると、後ろの本文まで一緒に消える。
pub(crate) fn truncate_inline(s: &str, max: usize) -> String {
    let normalized = without_controls(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_str(&normalized, max)
}

/// [`sanitize`] した文字列。除くものが無ければ（ほとんどの場合）写さない。
pub(crate) fn without_controls(s: &str) -> Cow<'_, str> {
    if has_terminal_controls(s) {
        Cow::Owned(sanitize(s))
    } else {
        Cow::Borrowed(s)
    }
}

/// サブエージェント由来の行に付ける帰属表示（` @<タスク名>`）を組み立てる。
///
/// サブエージェント内で走ったツールの結果は、メインループの出力と同じストリームへ
/// user イベントとしてインラインに混ざる。実ログでは 22 個のサブエージェントが並列で
/// 動き、ツール完了行の 69%（2,309 / 3,350 件）がサブエージェント由来だった。帰属が
/// 無いと画面が `✓ Bash` の羅列になり、どの `✓ Bash` が誰の作業かを後から追えない。
///
/// `task_description` は Agent 起動時の description（実ログの「PHP 版比較のバグ修正」
/// 等）で、並列タスクを一意に識別できる唯一の手掛かりのため優先する。サブエージェント
/// 内部からの結果でも description を持たない形式に備えて `subagent_type` へ落とす。
/// どちらも無いメインループの結果では空文字を返し、従来どおりの表示を保つ。
///
/// `user`（ツール完了行）と `assistant`（サブエージェントのツール使用・テキスト）の
/// 両方から使う。どちらもイベント top-level に同じキーで帰属情報を持つ。
pub(crate) fn subagent_attribution(value: &serde_json::Value) -> String {
    for key in ["task_description", "subagent_type"] {
        let owner = value[key].as_str().unwrap_or("").trim();
        if !owner.is_empty() {
            return format!(" @{}", truncate_inline(owner, 40));
        }
    }
    String::new()
}

/// Claude Code がモデル名の末尾へ混入させる壊れた SGR 断片を除去する。
///
/// 実際の stream-json では `claude-opus-5[1m]` のように ESC を欠いた装飾が
/// `init.model`、`modelUsage` のキー、`resolvedModel` に現れる。モデル ID の末尾に
/// ある数字とセミコロンだけの断片に限定し、通常の角括弧を含む名前は保持する。
pub(crate) fn normalize_model_name(model: &str) -> &str {
    let mut normalized = model;
    loop {
        let Some(prefix) = normalized.strip_suffix("m]") else {
            return normalized;
        };
        let Some((name, sgr)) = prefix.rsplit_once('[') else {
            return normalized;
        };
        if sgr.is_empty()
            || !sgr
                .split(';')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return normalized;
        }
        normalized = name;
    }
}

/// tool_result の `content` から本文を取り出す。文字列と、`text` を持つブロックの配列
/// （改行でつなぐ）の両形式に対応する。
pub(crate) fn tool_result_text(content: &serde_json::Value) -> Cow<'_, str> {
    match content {
        serde_json::Value::String(text) => Cow::Borrowed(text),
        serde_json::Value::Array(blocks) => Cow::Owned(
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => Cow::Borrowed(""),
    }
}

/// tool_result の `content` からサマリー（1 行・短縮済み）を抽出する。
///
/// 失敗時に診断が分かりやすくなるよう、`is_error: true` の tool_result から
/// 先頭の有意な 1 行を取り出して併記する用途で使う。文字列・配列いずれの
/// `content` 形式にも対応する。
pub(crate) fn extract_tool_result_summary(content: &serde_json::Value) -> String {
    let raw = tool_result_text(content);
    // 行に分ける前に除く。先頭の行が画面の消去などのエスケープシーケンスだけだと、除いた後に
    // 何も残らず、次の行にある理由が出ない。
    let raw = without_controls(&raw);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // <tool_use_error> が複数行を包む実データでもタグを残さない。
    let without_open = trimmed.strip_prefix("<tool_use_error>").unwrap_or(trimmed);
    let trimmed = without_open
        .strip_suffix("</tool_use_error>")
        .unwrap_or(without_open)
        .trim();
    // 先頭の有意な 1 行（空行を除く）を取得
    let first_line = trimmed
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    truncate_str(first_line, 120)
}

pub(crate) fn format_byte_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let bytes_f = bytes as f64;
    if bytes_f >= MB {
        format!("{:.1}MB", bytes_f / MB)
    } else if bytes_f >= KB {
        format!("{:.1}KB", bytes_f / KB)
    } else {
        format!("{bytes}B")
    }
}

/// 表示用に切り詰める。返却文字列の char 数は必ず `max` 以下になる。
///
/// 改行（LF / CR）は空白へ畳んでから切り詰める。呼び出し元はすべて「1 行の中へ
/// 埋め込む」用途だが、実データの Bash `command` はヒアドキュメントや複数行
/// スクリプトで改行を含み、2,797 件中 284 件が先頭 60 文字以内で改行していた。
/// そのまま埋め込むと 1 行のはずのツール行が複数行へ割れ、`\x1b[2m` を開いたまま
/// 改行して閉じる `\x1b[0m` が最終行にしか出ない（実ログの整形結果で 145 件）。
/// このモジュールは `break_open_line` まで作り込んで「1 イベント 1 行」を守って
/// いるので、切り詰め側でも行を割らないことを保証する。
///
/// エスケープシーケンスと制御文字も先に取り除く（[`sanitize`]）。ツールの出力の要約
/// （`stdout:` / `stderr:` / 失敗時の本文 / `result:` など）はここを通るが、実データでは
/// `make help` の色付きの出力がそのまま完了行に出ており、`clear` や TUI のコマンドの出力は
/// ペインの画面と tmux のスクロールバックを消し、OSC でタイトルやクリップボードを
/// 書き換え得た。制御文字を含まない文字列（ほとんど）は除去の処理を通らない。
pub(crate) fn truncate_str(s: &str, max: usize) -> String {
    let s = without_controls(s);
    let mut iter = s
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch });
    let mut prefix = String::new();
    for _ in 0..max {
        match iter.next() {
            Some(ch) => prefix.push(ch),
            None => return prefix,
        }
    }
    if iter.next().is_none() {
        return prefix;
    }
    // max が 3 以下の場合は省略記号 "..." を付けると max 文字を超えるため、
    // 単純に max 文字までで切り詰める（契約：返却文字列の char 数は max 以下）。
    if max <= 3 {
        return prefix;
    }
    let kept: String = prefix.chars().take(max - 3).collect();
    format!("{kept}...")
}

pub(crate) fn format_number(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result.chars().rev().collect()
}

/// トークン上限などのサイズを `1M` / `200K` / `64K` の単位で表現する。
/// 1000 未満や端数のあるサイズはカンマ区切りの数値にフォールバックする。
pub(crate) fn format_token_size(n: u64) -> String {
    if n >= 1_000_000 && n.is_multiple_of(1_000_000) {
        format!("{}M", n / 1_000_000)
    } else if n >= 1_000 && n.is_multiple_of(1_000) {
        format!("{}K", n / 1_000)
    } else {
        format_number(n)
    }
}

/// Unix epoch ミリ秒（古い実装との互換で秒も許容）をローカル時刻の短い表記にする。
pub(crate) fn format_epoch_millis_clock(timestamp: i64) -> Option<String> {
    let seconds = if timestamp > 1_000_000_000_000 {
        timestamp / 1000
    } else {
        timestamp
    };
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M").to_string())
}

/// ミリ秒を短い秒表記に整形する（例: 14837ms → 14.8s）。
pub(crate) fn format_millis_as_seconds(ms: u64) -> String {
    if ms.is_multiple_of(1000) {
        format!("{}s", ms / 1000)
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

/// ツールの timeout（ミリ秒）を `timeout=` 表示用の短い文字列にする。
/// 1000ms 以上は秒（例: 14000ms → `14s`）、未満はミリ秒（例: 500ms → `500ms`）で
/// 表示し、整数除算による "0s" 誤表示を避ける（Bash / Monitor / TaskOutput 共通）。
pub(crate) fn format_timeout_ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{}s", ms / 1000)
    } else {
        format!("{ms}ms")
    }
}
