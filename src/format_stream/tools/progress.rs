//! 長時間実行ツールの `tool_progress` ハートビート表示。

use anyhow::Result;
use std::io::Write;

use crate::format_stream::util::truncate_inline;

/// `tool_progress`: ツール名と経過時間を表示し、長時間処理が生存中だと分かるようにする。
///
/// `description` はツールに付けられた説明（実データの 70 件中 69 件にあり、
/// `Run the full Rust test suite` のような文）。サブエージェントが並列に動くと同じ
/// `Bash running` が何本も並ぶので、どの処理が続いているのかを示すために添える。
///
/// `subagent_retry` は、サブエージェントの API 呼び出しがリトライ中であることを示す。
/// `system` の `api_retry` と違い、どのタスクが待たされているのかはここにしか無い。
pub(crate) fn handle_tool_progress(value: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let tool_name = value["tool_name"].as_str().unwrap_or("");
    let Some(elapsed_seconds) = value["elapsed_time_seconds"].as_u64() else {
        return Ok(());
    };
    if tool_name.is_empty() {
        return Ok(());
    }

    let description = truncate_inline(value["description"].as_str().unwrap_or(""), 60);
    let description = if description.is_empty() {
        String::new()
    } else {
        format!(" \u{2014} {description}")
    };
    let retry = subagent_retry_note(&value["subagent_retry"]);
    let color = if retry.is_empty() {
        "\x1b[2m"
    } else {
        "\x1b[33m"
    };
    writeln!(
        out,
        "{color}  \u{23f1} {} running ({}{retry}){description}\x1b[0m",
        truncate_inline(tool_name, 80),
        format_elapsed(elapsed_seconds)
    )?;
    Ok(())
}

/// サブエージェントの API リトライを `, API retry 3/10: overloaded 529` の形で返す。
fn subagent_retry_note(retry: &serde_json::Value) -> String {
    let Some(attempt) = retry["attempt"].as_u64() else {
        return String::new();
    };
    let mut note = format!(", API retry {attempt}");
    if let Some(max_retries) = retry["max_retries"].as_u64() {
        note.push_str(&format!("/{max_retries}"));
    }
    let category = truncate_inline(retry["error_category"].as_str().unwrap_or(""), 40);
    let status = retry["error_status"].as_u64().map(|code| code.to_string());
    let cause = [Some(category).filter(|text| !text.is_empty()), status]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if !cause.is_empty() {
        note.push_str(&format!(": {cause}"));
    }
    note
}

/// 秒数を `45s` / `1m 30s` / `2h 5m 0s` の形にする。
pub(crate) fn format_elapsed(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}h {}m {}s",
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60
        )
    } else if seconds >= 60 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}
