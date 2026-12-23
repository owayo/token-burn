//! Edit ツールの新旧文字列からカラー差分を生成するモジュール。

use crate::format_stream::util::{first_string, sanitize_fragment, truncate_str};

pub(crate) fn format_tool_diff(tool_name: &str, input_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(input_json).ok()?;

    match tool_name {
        "Edit" => {
            let old = first_string(&v, &["old_string", "old_str"]);
            let new = first_string(&v, &["new_string", "new_str"]);
            if old.is_empty() && new.is_empty() {
                return None;
            }
            let diff = format_diff_lines(old, new);
            if diff.is_empty() { None } else { Some(diff) }
        }
        _ => None,
    }
}

/// 空文字列を 0 行として扱う行分割（`"".lines()` は 0 要素だが意図を明示する）。
///
/// 末尾の改行は「空の最終行」として保持する。`str::lines()` は末尾改行を落とすため、
/// これが無いと `"foo"` と `"foo\n"` が同じ行集合になり、EOF 改行を足すだけの Edit が
/// `(+0/-0)` かつ差分表示なしで「変更なし」に見えてしまう。
fn split_lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = s.lines().collect();
    if s.ends_with('\n') {
        lines.push("");
    }
    lines
}

/// 共通プレフィックス行数と、それ以降の共通サフィックス行数を返す。
fn common_affix_lens(old_lines: &[&str], new_lines: &[&str]) -> (usize, usize) {
    let prefix_len = old_lines
        .iter()
        .zip(new_lines.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let old_rest = &old_lines[prefix_len..];
    let new_rest = &new_lines[prefix_len..];
    let suffix_len = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (prefix_len, suffix_len)
}

/// 共通プレフィックス/サフィックスを除いた実変更行数を (追加, 削除) で返す。
/// `format_diff_lines` が表示する `+` / `-` 行数と常に一致する。
/// 行数差分（new - old）ではないため、同一行数の in-place 置換でも
/// `(+1/-1)` のように実変更が表れる。
pub(crate) fn changed_line_counts(old: &str, new: &str) -> (usize, usize) {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let (prefix_len, suffix_len) = common_affix_lens(&old_lines, &new_lines);
    let added = new_lines.len() - prefix_len - suffix_len;
    let removed = old_lines.len() - prefix_len - suffix_len;
    (added, removed)
}

/// 新旧テキスト間のカラー差分を生成する。
/// 共通のプレフィックス/サフィックス行を検出し、変更部分のみ表示する。
pub(crate) fn format_diff_lines(old: &str, new: &str) -> String {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let (prefix_len, suffix_len) = common_affix_lens(&old_lines, &new_lines);

    let old_changed = &old_lines[prefix_len..old_lines.len() - suffix_len];
    let new_changed = &new_lines[prefix_len..new_lines.len() - suffix_len];

    if old_changed.is_empty() && new_changed.is_empty() {
        return String::new();
    }

    let max_context = 2;
    let max_changed = 12;
    let mut result = String::new();

    // プレフィックスからのコンテキスト（末尾N行）
    let ctx_start = prefix_len.saturating_sub(max_context);
    for line in &old_lines[ctx_start..prefix_len] {
        result.push_str(&format!("\x1b[2m    {}\x1b[0m\n", shown(line)));
    }

    // 削除行
    for (i, line) in old_changed.iter().enumerate() {
        if i >= max_changed {
            result.push_str(&format!(
                "\x1b[31m  ... ({} more)\x1b[0m\n",
                old_changed.len() - max_changed
            ));
            break;
        }
        result.push_str(&format!("\x1b[31m  - {}\x1b[0m\n", shown(line)));
    }

    // 追加行
    for (i, line) in new_changed.iter().enumerate() {
        if i >= max_changed {
            result.push_str(&format!(
                "\x1b[32m  ... ({} more)\x1b[0m\n",
                new_changed.len() - max_changed
            ));
            break;
        }
        result.push_str(&format!("\x1b[32m  + {}\x1b[0m\n", shown(line)));
    }

    // サフィックスからのコンテキスト（先頭N行）
    let suffix_start = old_lines.len() - suffix_len;
    let suffix_show = std::cmp::min(suffix_len, max_context);
    for line in &old_lines[suffix_start..suffix_start + suffix_show] {
        result.push_str(&format!("\x1b[2m    {}\x1b[0m\n", shown(line)));
    }

    result
}

/// 差分の 1 行として出す文字列。圧縮した JS や 1 行の JSON では 1 行が数 MB になり得るので、
/// 行数だけでなく長さにも上限を置く。
fn shown(line: &str) -> String {
    const MAX_LINE: usize = 500;
    truncate_str(&sanitize_fragment(line), MAX_LINE)
}
