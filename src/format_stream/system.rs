//! `system` イベント（サブエージェント進捗・通知・完了通知・文脈圧縮・API リトライ・
//! モデルの拒否・フック診断・保存の失敗）の表示を担うモジュール。`handle_system_event` は
//! subtype ごとに `write_*` ヘルパーへディスパッチする薄い入口。

use anyhow::Result;
use std::collections::HashMap;
use std::io::Write;

use crate::format_stream::rate_limit::format_reset_suffix;
use crate::format_stream::tools::progress::format_elapsed;
use crate::format_stream::util::{
    first_non_empty_string, format_millis_as_seconds, format_number, normalize_model_name,
    truncate_inline, truncate_str,
};

/// セッション ID とタスク ID を組にし、連結ログでも別セッションの説明を混ぜない。
pub(crate) type TaskDescriptions = HashMap<(String, String), String>;

/// 表示対象の system イベントを subtype ごとの処理へ振り分ける。
pub(crate) fn handle_system_event(
    v: &serde_json::Value,
    out: &mut impl Write,
    task_descriptions: &mut TaskDescriptions,
) -> Result<()> {
    let subtype = v["subtype"].as_str().unwrap_or("");
    // 更新イベントには説明が無い。開始・進捗の ID と結び付けて、並列実行中でも
    // 完了や失敗の対象を追えるようにする。通知後に更新が届くため、対応は保持する。
    if matches!(subtype, "task_started" | "task_progress")
        && let Some(id) = v["task_id"].as_str().filter(|id| !id.trim().is_empty())
        && let Some(description) = v["description"]
            .as_str()
            .filter(|description| !description.trim().is_empty())
    {
        let key = (
            v["session_id"].as_str().unwrap_or("").to_string(),
            id.to_string(),
        );
        if subtype == "task_started" {
            task_descriptions.insert(key, truncate_inline(description, 60));
        } else {
            // 進捗の説明は変わることがあるため、開始時の説明が無い場合だけ補う。
            task_descriptions
                .entry(key)
                .or_insert_with(|| truncate_inline(description, 60));
        }
    }
    match subtype {
        "init" => write_session_init(v, out)?,
        "compact_boundary" => write_compact_boundary(v, out)?,
        "task_started" => write_task_started(v, out)?,
        "task_progress" => write_task_progress(v, out)?,
        "task_notification" => write_task_notification(v, out, task_descriptions)?,
        "task_updated" => write_task_updated(v, out, task_descriptions)?,
        "notification" => write_notification(v, out)?,
        "informational" => write_informational(v, out)?,
        "ui_log" => write_ui_log(v, out)?,
        "permission_denied" => write_permission_denied(v, out)?,
        "api_retry" => write_api_retry(v, out)?,
        "model_refusal_fallback" => write_model_refusal_fallback(v, out)?,
        "model_refusal_no_fallback" => write_model_refusal_no_fallback(v, out)?,
        "session_writes_lost" => write_session_writes_lost(v, out)?,
        "hook_progress" | "hook_response" => {
            handle_hook_output(v, out)?;
        }
        "status" if v["compact_result"].as_str() == Some("failed") => {
            write_compaction_failure(v, out)?;
        }
        "status" | "thinking_tokens" => {
            // 実データで高頻度に出る内部ステータス系イベントは表示しない（文脈の圧縮の
            // 失敗だけは上で出す。成功は compact_boundary が前後のトークン数と共に伝える）。
            // status:requesting はリクエスト状態の通知、thinking_tokens はセッション
            // 累積の推定トークン数（estimated_tokens / estimated_tokens_delta）であり、
            // いずれも表示するとノイズになる。思考中の進捗は thinking_delta のドット
            // 表示、正確なトークン総数は result.usage の集計表示に委ねる。
        }
        "vcs_state_changed" => write_vcs_state_changed(v, out)?,
        "background_tasks_changed" => {
            // 実行中バックグラウンドタスク一覧のスナップショット通知。タスクの増減の
            // たびに発火する（実データで 1 セッション十数回）が、個々の開始・完了は
            // task_started / task_notification で既に表示しており、重複表示は
            // ノイズになるため明示的に無視する。
        }
        "commands_changed" => {
            // 利用可能なスキル/コマンド一覧のスナップショット通知。1 件で数百 KB に
            // 達する巨大イベント（実データで 414KB）で、一覧の中身はセッションの
            // 実行内容と無関係なため明示的に無視する。
        }
        _ => {} // hook_started 等は無視
    }
    Ok(())
}

/// 文脈圧縮で減ったトークン数と所要時間を表示する。
///
/// 実ログの `compact_metadata` は圧縮前後のトークン数を持つ。これを表示しないと、
/// 長時間実行で文脈が大きく変わった時点を整形済みログから追えない。
fn write_compact_boundary(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let metadata = &v["compact_metadata"];
    let mut attrs = Vec::new();
    match (
        metadata["pre_tokens"].as_u64(),
        metadata["post_tokens"].as_u64(),
    ) {
        (Some(pre), Some(post)) => attrs.push(format!(
            "{} \u{2192} {} tokens",
            format_number(pre),
            format_number(post)
        )),
        (Some(pre), None) => attrs.push(format!("before:{} tokens", format_number(pre))),
        (None, Some(post)) => attrs.push(format!("after:{} tokens", format_number(post))),
        (None, None) => {}
    }
    if let Some(ms) = metadata["duration_ms"].as_u64() {
        attrs.push(format_millis_as_seconds(ms));
    }
    if attrs.is_empty() {
        return Ok(());
    }
    let trigger = metadata["trigger"].as_str().unwrap_or("");
    let trigger = if trigger.is_empty() {
        String::new()
    } else {
        format!(" ({})", truncate_inline(trigger, 20))
    };
    writeln!(
        out,
        "\x1b[2m  \u{1f5dc} Context compacted{}: {}\x1b[0m",
        trigger,
        attrs.join(", ")
    )?;
    Ok(())
}

/// 直前に表示した `init` と同じ内容の `init` か（表示しない）を判定し、記録を更新する。
///
/// Claude Code は同じセッションの `init` をターンごとに出す（バックグラウンドの
/// サブエージェントの完了通知で走るターンを含む。実データで 1 プロセス最大 8 回）。
/// セッション ID・モデル・CLI バージョン・権限モードが同じなら同じ情報の繰り返しなので、
/// 「セッションにつき 1 行」を保つ。どれかが変われば（連結したログの別セッション等）表示する。
pub(crate) fn is_repeated_init(v: &serde_json::Value, last_init: &mut Option<String>) -> bool {
    if v["subtype"].as_str() != Some("init") {
        return false;
    }
    let key = [
        "session_id",
        "model",
        "claude_code_version",
        "permissionMode",
    ]
    .map(|field| v[field].as_str().unwrap_or(""))
    .join("\0");
    if last_init.as_deref() == Some(key.as_str()) {
        return true;
    }
    *last_init = Some(key);
    false
}

/// `init`: セッション開始時のモデル・CLI バージョン・権限モードを 1 行で表示する。
///
/// これらはログ中の他のどのイベントにも現れない。`result.modelUsage` からは
/// 実際に課金されたモデルしか分からず、CLI のバージョンと権限モード
/// （`bypassPermissions` で走ったのか）は完全に失われていた。セッションにつき
/// 1 行だけなのでノイズにならない。
fn write_session_init(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let model = normalize_model_name(v["model"].as_str().unwrap_or(""));
    let mut attrs = Vec::new();
    if let Some(version) = v["claude_code_version"]
        .as_str()
        .filter(|version| !version.is_empty())
    {
        attrs.push(format!("v{}", truncate_inline(version, 20)));
    }
    if let Some(mode) = v["permissionMode"].as_str().filter(|mode| !mode.is_empty()) {
        attrs.push(truncate_inline(mode, 24));
    }
    if model.is_empty() && attrs.is_empty() {
        return Ok(());
    }

    let model = if model.is_empty() {
        "?".to_string()
    } else {
        truncate_inline(model, 40)
    };
    if attrs.is_empty() {
        writeln!(out, "\x1b[2m  \u{2139} Session {}\x1b[0m", model)?;
    } else {
        writeln!(
            out,
            "\x1b[2m  \u{2139} Session {} ({})\x1b[0m",
            model,
            attrs.join(", ")
        )?;
    }
    Ok(())
}

/// `model_refusal_fallback`: 拒否後に再試行するモデルと拒否カテゴリを表示する。
///
/// `content` と `api_refusal_explanation` は拒否された本文や長いポリシー説明を含むため、
/// 出力せず、モデル名と構造化カテゴリだけを表示する。
fn write_model_refusal_fallback(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let original = normalize_model_name(v["original_model"].as_str().unwrap_or(""));
    let fallback = normalize_model_name(v["fallback_model"].as_str().unwrap_or(""));
    if original.is_empty() && fallback.is_empty() {
        return Ok(());
    }

    let original = if original.is_empty() { "?" } else { original };
    let fallback = if fallback.is_empty() { "?" } else { fallback };
    let category = v["api_refusal_category"].as_str().unwrap_or("");
    let category = if category.is_empty() {
        String::new()
    } else {
        format!(" (category:{})", truncate_inline(category, 30))
    };
    writeln!(
        out,
        "\x1b[33m  \u{21aa} Model refusal fallback: {} \u{2192} {}{}\x1b[0m",
        truncate_inline(original, 40),
        truncate_inline(fallback, 40),
        category
    )?;
    Ok(())
}

/// `model_refusal_no_fallback`: モデルが応答を拒否し、別のモデルでの再試行もしなかった
/// ことを表示する。ターンはここで終わる。
///
/// 拒否された内容とその説明（`content` / `api_refusal_explanation`）を出さないのは
/// [`write_model_refusal_fallback`] と同じ。
fn write_model_refusal_no_fallback(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let model = normalize_model_name(v["original_model"].as_str().unwrap_or(""));
    let model = if model.is_empty() { "?" } else { model };
    let category = v["api_refusal_category"].as_str().unwrap_or("");
    let category = if category.is_empty() {
        String::new()
    } else {
        format!(" (category:{})", truncate_inline(category, 30))
    };
    writeln!(
        out,
        "\x1b[33m  \u{26a0} Model refused without a fallback: {}{}\x1b[0m",
        truncate_inline(model, 40),
        category
    )?;
    Ok(())
}

/// `session_writes_lost`: ディスクの空きや割り当ての不足で、セッションの記録か設定を保存
/// できなかったことを表示する。
///
/// 最後の `result` の後に 1 度だけ届き、終了コードは 0 のままなので、出さないと正常に
/// 終わったようにしか見えない。会話の記録（`transcript`）が欠けると、そのセッションを
/// 再開しても会話の一部が抜けている。
fn write_session_writes_lost(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let code = v["error_code"].as_str().unwrap_or("");
    let code = if code.is_empty() {
        String::new()
    } else {
        format!(" ({})", truncate_inline(code, 20))
    };
    let lost: Vec<String> = v["lost"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str())
        .filter(|item| !item.is_empty())
        .take(5)
        .map(|item| truncate_inline(item, 30))
        .collect();
    let detail = if lost.is_empty() {
        String::new()
    } else {
        format!(": {}", lost.join(", "))
    };
    let consequence = if lost.iter().any(|item| item == "transcript") {
        " \u{2014} resuming this session may miss part of the conversation"
    } else {
        ""
    };
    writeln!(
        out,
        "\x1b[31m  \u{26a0} Session writes lost{code}{detail}{consequence}\x1b[0m"
    )?;
    Ok(())
}

/// `status` の `compact_result:"failed"`: 文脈の圧縮に失敗したことを表示する。
///
/// 圧縮できないまま文脈が上限に達すると、実行はそこで進めなくなる。成功したときの
/// `compact_boundary` は出るので、失敗だけが何も残らなかった。
fn write_compaction_failure(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let error = truncate_inline(v["compact_error"].as_str().unwrap_or(""), 160);
    let error = if error.is_empty() {
        String::new()
    } else {
        format!(": {error}")
    };
    writeln!(
        out,
        "\x1b[33m  \u{26a0} Context compaction failed{error}\x1b[0m"
    )?;
    Ok(())
}

/// `vcs_state_changed`: バージョン管理状態の変更通知を表示する。
///
/// 実データは git hook（git-sc 等）による自動 commit で `kind:"commit"` を、
/// 自動 push で `kind:"push"` を持つ。無人実行中にコミットや push が作られた記録は
/// セッション後の変更追跡の手掛かりで、落とすと「いつの間にかコミットが増えている」
/// 理由をログから追えない。`branch` も併記する（実データで `push` に付随）。
/// main へ push したのか作業ブランチへ push したのかは影響範囲が全く違うため、
/// kind だけでは無人実行の結果として何が起きたのか判断できない。
/// `cwd` は対象リポジトリと重複するので表示しない。
fn write_vcs_state_changed(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let kind = v["kind"].as_str().unwrap_or("");
    if kind.is_empty() {
        return Ok(());
    }
    let branch = match v["branch"].as_str().filter(|branch| !branch.is_empty()) {
        Some(branch) => format!(" ({})", truncate_inline(branch, 40)),
        None => String::new(),
    };
    writeln!(
        out,
        "\x1b[2m  \u{2387} VCS {}{}\x1b[0m",
        truncate_inline(kind, 30),
        branch
    )?;
    Ok(())
}

/// `task_started`: サブエージェント開始の説明と具体的なエージェント種別を表示する。
fn write_task_started(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let desc = v["description"].as_str().unwrap_or("");
    let task_type = v["task_type"].as_str().unwrap_or("");
    let subagent_type = v["subagent_type"].as_str().unwrap_or("");
    // local_agent のような実行方式より general-purpose / Explore などの具体的な
    // サブエージェント種別を優先する。local_bash には subagent_type が無いため、
    // 従来どおり task_type を表示する。
    let display_type = if subagent_type.is_empty() {
        task_type
    } else {
        subagent_type
    };
    let mut attrs = Vec::new();
    if !display_type.is_empty() {
        attrs.push(truncate_inline(display_type, 30));
    }
    // 入れ子起動（サブエージェントが起動したサブエージェント）は実行時間とトークン
    // 消費が指数的に膨らむ。`result.subagent_stats.max_depth` は最終集計しか持たない
    // ため、これを落とすと「どのタスクが深いのか」を追えない。深さ 1 は通常の
    // トップレベル起動でノイズになるので 2 以上のときだけ添える。
    if let Some(depth) = v["spawn_depth"].as_u64().filter(|depth| *depth >= 2) {
        attrs.push(format!("depth:{depth}"));
    }
    // `spawn_depth` が付くのは `local_agent` だけ（実データ 30 件）で、サブエージェント
    // が起動した background Bash は `owned_by_subagent:true` の `local_bash`（84 件）
    // として届き、深さの手掛かりを一切持たない。入れ子起動のコストを追うという
    // `depth:` と同じ目的なので、こちらも印を付ける。
    if v["owned_by_subagent"].as_bool() == Some(true) {
        attrs.push("nested".to_string());
    }
    // `is_backgrounded` は表示しない。Claude Code はサブエージェントを常に背景で
    // 起動するため実データの local_agent では 50 件すべて true で情報量が無く、
    // 長時間 Bash の自動バックグラウンド移行は完了行の `assistantAutoBackgrounded`、
    // 明示的な背景起動は `Agent` ツール行の `run_in_background` で既に見えている。
    if !desc.is_empty() {
        if !attrs.is_empty() {
            writeln!(
                out,
                "\x1b[2m  \u{23f3} {} ({})\x1b[0m",
                truncate_str(desc, 80),
                attrs.join(", ")
            )?;
        } else {
            writeln!(out, "\x1b[2m  \u{23f3} {}\x1b[0m", truncate_str(desc, 80))?;
        }
    }
    Ok(())
}

/// `task_progress`: サブエージェント進捗の説明・最後のツール名・累積トークンを表示する。
///
/// `usage.total_tokens` は実データ 1,254 件すべてに入り、10 万トークン級が常態
/// （`{"total_tokens":99967,"tool_uses":3,"duration_ms":8571}`）。token-burn は
/// トークン消費の可視化そのものが目的である一方、`result.usage` はメインループ分しか
/// 持たない（`modelUsage` の合計を併記しているのと同じ問題）。進捗行に載せれば、
/// どのサブエージェントが枠を食っているかを実行中に読み取れる。`tool_uses` /
/// `duration_ms` は完了時の `✓ Agent [duration:… tokens:…]` と重複するので出さない。
fn write_task_progress(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let desc = v["description"].as_str().unwrap_or("");
    if desc.is_empty() {
        return Ok(());
    }
    let mut attrs = Vec::new();
    if let Some(tool) = v["last_tool_name"].as_str().filter(|tool| !tool.is_empty()) {
        attrs.push(truncate_inline(tool, 80));
    }
    if let Some(tokens) = v["usage"]["total_tokens"]
        .as_u64()
        .filter(|tokens| *tokens > 0)
    {
        attrs.push(format!("tokens:{}", format_number(tokens)));
    }
    if attrs.is_empty() {
        writeln!(out, "\x1b[2m  \u{1f504} {}\x1b[0m", truncate_str(desc, 80))?;
    } else {
        writeln!(
            out,
            "\x1b[2m  \u{1f504} {} ({})\x1b[0m",
            truncate_str(desc, 80),
            attrs.join(", ")
        )?;
    }
    Ok(())
}

/// `task_notification`: completed / failed / stopped を usage 付きで表示する。
///
/// `summary` は通常、タスクの説明（`task_started` の description と同じ文）を持つ。
/// ところが `summary_is_report: true` の通知では、サブエージェントの最終報告の本文
/// そのもの（複数行で数百〜数千文字）が入る（Claude Code 2.1.32x の実データで 10 件）。
/// これを先頭 60 文字で切ると、報告の書き出し（`Task done: I checked the 260 ...` や
/// `[harness: subagent output matched ...]` の注記）だけが残り、どのタスクが終わったのかを
/// 読み取れなかった。報告の本文はサブエージェントの最終メッセージとして
/// `💬 @<タスク名>` の行に既に出ているので、この場合は `task_started` / `task_progress` で
/// 覚えたタスクの説明を見出しにする（[`report_task_description`]）。
fn write_task_notification(
    v: &serde_json::Value,
    out: &mut impl Write,
    task_descriptions: &TaskDescriptions,
) -> Result<()> {
    let status = v["status"].as_str().unwrap_or("");
    let report_description = report_task_description(v, task_descriptions);
    let summary = report_description.unwrap_or_else(|| v["summary"].as_str().unwrap_or(""));
    let usage_attrs = task_notification_usage_attrs(v);
    let usage_text = if usage_attrs.is_empty() {
        String::new()
    } else {
        format!(" ({})", usage_attrs.join(", "))
    };
    if status == "completed" {
        if !summary.is_empty() {
            writeln!(
                out,
                "\x1b[32m  \u{2705} {}{}\x1b[0m",
                truncate_str(summary, 60),
                usage_text
            )?;
        } else {
            writeln!(
                out,
                "\x1b[32m  \u{2705} Task completed{}\x1b[0m",
                usage_text
            )?;
        }
    } else if status == "failed" {
        let report = v["summary"].as_str().unwrap_or("");
        if let Some(description) = report_description.filter(|_| !report.trim().is_empty()) {
            // 報告の本文は失敗の理由を含み得るので、説明を見出しにしたうえで本文の先頭も添える
            // （task_updated の `Task failed (<説明>): <理由>` と同じ形）。
            writeln!(
                out,
                "\x1b[31m  \u{274c} Task failed ({}): {}{}\x1b[0m",
                description,
                truncate_inline(report, 100),
                usage_text
            )?;
        } else if !summary.is_empty() {
            writeln!(
                out,
                "\x1b[31m  \u{274c} Task failed: {}{}\x1b[0m",
                truncate_str(summary, 100),
                usage_text
            )?;
        } else {
            writeln!(out, "\x1b[31m  \u{274c} Task failed{}\x1b[0m", usage_text)?;
        }
    } else if status == "stopped" {
        // TaskStop で停止された場合
        if !summary.is_empty() {
            writeln!(
                out,
                "\x1b[33m  \u{23f9} Task stopped: {}{}\x1b[0m",
                truncate_str(summary, 60),
                usage_text
            )?;
        } else {
            writeln!(out, "\x1b[33m  \u{23f9} Task stopped{}\x1b[0m", usage_text)?;
        }
    }
    Ok(())
}

/// `summary_is_report: true` の通知について、見出しにするタスクの説明を返す。
///
/// 報告ではない通知と、説明を覚えていない通知（開始・進捗を含まない抜粋ログ）は `None`
/// を返し、呼び出し側は従来どおり `summary` を出す。
fn report_task_description<'a>(
    v: &serde_json::Value,
    task_descriptions: &'a TaskDescriptions,
) -> Option<&'a str> {
    if v["summary_is_report"].as_bool() != Some(true) {
        return None;
    }
    let id = v["task_id"].as_str().filter(|id| !id.trim().is_empty())?;
    task_descriptions
        .get(&(
            v["session_id"].as_str().unwrap_or("").to_string(),
            id.to_string(),
        ))
        .map(String::as_str)
}

/// `task_updated`: 対象タスクの説明、状態遷移、失敗時の原因を表示する。
fn write_task_updated(
    v: &serde_json::Value,
    out: &mut impl Write,
    task_descriptions: &TaskDescriptions,
) -> Result<()> {
    let patch = &v["patch"];
    let status = patch["status"].as_str().unwrap_or("");
    let owner = v["task_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .map(|id| {
            match task_descriptions.get(&(
                v["session_id"].as_str().unwrap_or("").to_string(),
                id.to_string(),
            )) {
                Some(description) => format!(" ({description})"),
                // 開始・進捗を含まない抜粋ログでも、更新の対象を識別できるようにする。
                None => format!(" (task:{})", truncate_inline(id, 40)),
            }
        })
        .unwrap_or_default();
    match status {
        "completed" => {
            writeln!(out, "\x1b[32m  \u{2705} Task completed{owner}\x1b[0m")?;
        }
        "failed" | "cancelled" | "killed" => {
            // 実データの失敗 patch は原因を error に持つ（例: "Agent terminated early
            // due to an API error: ..."）。これを落とすと "Task failed" だけが残り、
            // 無人実行でサブエージェントが死んだ理由を後から追えなくなる。
            let reason = patch["error"]
                .as_str()
                .filter(|reason| !reason.is_empty())
                .map(|reason| format!(": {}", truncate_inline(reason, 100)))
                .unwrap_or_default();
            writeln!(
                out,
                "\x1b[31m  \u{274c} Task {status}{owner}{reason}\x1b[0m"
            )?;
        }
        status if !status.is_empty() => {
            writeln!(
                out,
                "\x1b[2m  \u{2139} Task {}{owner}\x1b[0m",
                truncate_inline(status, 40)
            )?;
        }
        // status を伴わない patch もある。バックグラウンド移行はタスクの出力が
        // インラインに出なくなる理由そのものなので、状態変化として表示する。
        _ if patch["is_backgrounded"].as_bool() == Some(true) => {
            writeln!(out, "\x1b[2m  \u{2139} Task backgrounded{owner}\x1b[0m")?;
        }
        _ => {}
    }
    Ok(())
}

/// 権限拒否のツール名・帰属・理由を、長い定型の案内より優先して表示する。
///
/// ツール完了のエラー本文にも拒否は出るが、無人実行で承認できなかった等の
/// 構造化された理由はこのイベントだけにある。任意フィールドが欠けても拒否は表示する。
fn write_permission_denied(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let tool = first_non_empty_string(v, &["tool_name"]);
    let tool = if tool.is_empty() { "?" } else { tool };
    let agent = first_non_empty_string(v, &["agent_id"]);
    let agent = if agent.is_empty() {
        String::new()
    } else {
        format!(" @{}", truncate_inline(agent, 40))
    };
    let kind = first_non_empty_string(v, &["decision_reason_type"]);
    let kind = if kind.is_empty() {
        String::new()
    } else {
        format!(" ({})", truncate_inline(kind, 30))
    };
    let reason = first_non_empty_string(v, &["decision_reason", "message"]);
    let reason = if reason.is_empty() {
        String::new()
    } else {
        format!(": {}", truncate_inline(reason, 120))
    };
    writeln!(
        out,
        "\x1b[33m  \u{26a0} Permission denied: {}{}{}{}\x1b[0m",
        truncate_inline(tool, 40),
        agent,
        kind,
        reason,
    )?;
    Ok(())
}

/// `notification`: Claude Code のシステム通知（stop hook エラー等）を表示する。
fn write_notification(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let text = v["text"].as_str().unwrap_or("");
    if !text.is_empty() {
        let key = v["key"].as_str().unwrap_or("");
        let detail = if key.is_empty() {
            truncate_str(text, 100)
        } else {
            format!("{} ({})", truncate_str(text, 80), truncate_str(key, 40))
        };
        if v["priority"].as_str() == Some("immediate") {
            writeln!(out, "\x1b[31m  \u{26a0} Notification: {}\x1b[0m", detail)?;
        } else {
            writeln!(out, "\x1b[33m  \u{26a0} Notification: {}\x1b[0m", detail)?;
        }
    }
    Ok(())
}

/// Claude Code がフック等から受け取った案内を、本文と独立した 1 行で表示する。
///
/// `prevent_continuation` は、この案内の後に実行が止まることを示す（Stop フックが続行を
/// 認めなかったときなど）。止まった理由はここにしか無いので、`level:"warning"` と同じく
/// 警告として目立たせる。
fn write_informational(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let text = truncate_inline(v["content"].as_str().unwrap_or(""), 160);
    if text.trim().is_empty() {
        return Ok(());
    }
    if v["prevent_continuation"].as_bool() == Some(true) {
        writeln!(
            out,
            "\x1b[33m  \u{26a0} Notice (execution stops): {text}\x1b[0m"
        )?;
    } else if v["level"].as_str() == Some("warning") {
        writeln!(out, "\x1b[33m  \u{26a0} Notice: {text}\x1b[0m")?;
    } else {
        writeln!(out, "\x1b[2m  \u{2139} Notice: {text}\x1b[0m")?;
    }
    Ok(())
}

/// `ui_log`: プラグインが Claude Code の画面へ出すログを表示する。
///
/// 実データでは `{"plugin":"<プラグイン名>","text":"its session.append hook was skipped. ..."}`
/// のように、プラグインのフックが実行されなかった事実を伝える。対話実行なら画面に出る
/// 内容だが、`-p` の無人実行ではこのイベントにしか残らない。未知の subtype として
/// 捨てていた頃は、フックが動かなかった理由を整形済みログから追えなかった。
fn write_ui_log(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let text = v["text"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Ok(());
    }
    let plugin = v["plugin"].as_str().unwrap_or("").trim();
    let source = if plugin.is_empty() {
        "UI log".to_string()
    } else {
        truncate_inline(plugin, 40)
    };
    writeln!(
        out,
        "\x1b[2m  \u{2139} {}: {}\x1b[0m",
        source,
        truncate_inline(text, 160)
    )?;
    Ok(())
}

/// この時間以上待つ API リトライだけ、次の試行までの時間を書く。数秒の待ちは毎回の
/// リトライに付くので、書くと行が長くなるだけで得るものが無い。
const RETRY_DELAY_SHOWN_FROM_SECS: u64 = 10;

/// `api_retry`: API リトライの試行回数とエラー情報を表示する。
///
/// 使用量の上限に達したときは、リセットまで Claude Code 自身が待つことがある（公式の
/// 型定義によれば 1 回の待ちは最長 6 時間）。その間は何も届かないので、何を待っていて、
/// いつまで待つのかを書かないと、止まっているのと見分けがつかない。
fn write_api_retry(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let attempt = v["attempt"].as_u64().unwrap_or(0);
    let max_retries = v["max_retries"].as_u64().unwrap_or(0);
    let error = v["error"].as_str().unwrap_or("");
    let status = v["error_status"]
        .as_u64()
        .map(|s| format!(" ({})", s))
        .unwrap_or_default();
    let wait = api_retry_wait_suffix(v);
    // 実データには error フィールドの無い api_retry がある。"unknown" を補うと
    // それ自体がエラー名のように見えて紛らわしいため、試行回数と status だけ出す。
    if error.is_empty() || error == "unknown" {
        writeln!(
            out,
            "\x1b[33m  \u{26a0} API retry {}/{}{}{}\x1b[0m",
            attempt, max_retries, status, wait
        )?;
    } else {
        writeln!(
            out,
            "\x1b[33m  \u{26a0} API retry {}/{}: {}{}{}\x1b[0m",
            attempt,
            max_retries,
            // エラー文は API の応答に由来する。1 行に畳み、制御文字を除いてから埋め込む。
            truncate_inline(error, 160),
            status,
            wait
        )?;
    }
    Ok(())
}

/// API リトライが何をどれだけ待っているかを ` — ...` の形で返す。書くことが無ければ空文字列。
fn api_retry_wait_suffix(v: &serde_json::Value) -> String {
    let mut notes = Vec::new();
    if let Some(waited_ms) = v["no_response"]["waited_ms"].as_u64() {
        notes.push(format!(
            "no response for {}",
            format_elapsed(waited_ms / 1000)
        ));
    }
    if let Some(limit) = v["usage_limit"].as_object() {
        let name = limit
            .get("rate_limit_type")
            .and_then(|name| name.as_str())
            .map(|name| truncate_inline(name, 40))
            .filter(|name| !name.is_empty())
            .map(|name| format!("the {name} limit"))
            .unwrap_or_else(|| "the usage limit".to_string());
        let resets = format_reset_suffix(limit.get("resets_at").and_then(|at| at.as_i64()));
        let resets = match resets.trim_start() {
            "" => String::new(),
            resets => format!(" ({resets})"),
        };
        notes.push(format!("waiting for {name}{resets}"));
    }
    if let Some(delay_secs) = v["retry_delay_ms"]
        .as_u64()
        .map(|ms| ms / 1000)
        .filter(|secs| *secs >= RETRY_DELAY_SHOWN_FROM_SECS)
    {
        notes.push(format!("next attempt in {}", format_elapsed(delay_secs)));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" \u{2014} {}", notes.join(", "))
    }
}

/// 所要時間は usage の値を優先し、通知本体だけに記録された場合も拾う。
fn task_notification_usage_attrs(notification: &serde_json::Value) -> Vec<String> {
    let usage = &notification["usage"];
    let mut attrs = Vec::new();
    if let Some(duration_ms) = usage["duration_ms"]
        .as_u64()
        .or_else(|| notification["duration_ms"].as_u64())
    {
        let dur_s = duration_ms / 1000;
        attrs.push(format!("{}m {}s", dur_s / 60, dur_s % 60));
    }
    if let Some(tokens) = usage["total_tokens"].as_u64() {
        attrs.push(format!("{} tokens", format_number(tokens)));
    }
    // 再開したプロセスが、前のプロセスで終わりを記録できなかったタスクを閉じた印
    // （`unfinished_at_resume` / `worker_restart`）。書かないと、この実行の中でタスクを
    // 止めたか失敗したように見える。
    if let Some(reason) = notification["reason"]
        .as_str()
        .filter(|reason| !reason.is_empty())
    {
        attrs.push(truncate_inline(reason, 40));
    }
    attrs
}

/// フックの stderr/output がある場合だけ表示する。
/// 成功して何も出力していない通常フックはノイズになるため表示しない。
///
/// 実データの `hook_response` は `output` / `stdout` / `stderr` を常に持ち、
/// 失敗時は stderr にだけ内容が入る。空文字を飛ばして次の候補へ進まないと
/// フック失敗の診断が最も欲しい場面で "no output" にしかならない。
fn handle_hook_output(v: &serde_json::Value, out: &mut impl Write) -> Result<()> {
    let outcome = v["outcome"].as_str().unwrap_or("");
    let exit_code = v["exit_code"].as_i64();
    let has_failure =
        outcome != "success" && !outcome.is_empty() || exit_code.is_some_and(|code| code != 0);
    // 成功したフックの「中身の無い JSON」は出力が無いのと同じに扱う。失敗したフックでは
    // 何が出たかが診断の手掛かりなので、そのまま残す。
    let detail = ["output", "stderr", "stdout"]
        .iter()
        .find_map(|key| {
            v[*key]
                .as_str()
                .filter(|s| !s.trim().is_empty() && (has_failure || !is_empty_hook_json(s)))
        })
        .unwrap_or("");

    if detail.is_empty() && !has_failure {
        return Ok(());
    }

    let hook = first_non_empty_string(v, &["hook_name", "hook_event"]);
    let hook = truncate_inline(if hook.is_empty() { "hook" } else { hook }, 80);
    if !has_failure && let Some(message) = hook_system_message(detail) {
        writeln!(
            out,
            "\x1b[2m  \u{2139} Hook {}: {}\x1b[0m",
            hook,
            truncate_inline(&message, 160)
        )?;
        return Ok(());
    }
    let mut attrs = Vec::new();
    if !outcome.is_empty() {
        attrs.push(format!("outcome:{}", truncate_inline(outcome, 40)));
    }
    if let Some(code) = exit_code {
        attrs.push(format!("exit:{code}"));
    }
    let attr_text = if attrs.is_empty() {
        String::new()
    } else {
        format!(" ({})", attrs.join(", "))
    };
    let message = if detail.is_empty() {
        "no output".to_string()
    } else {
        truncate_inline(detail, 100)
    };
    let color = if has_failure { "\x1b[31m" } else { "\x1b[33m" };
    writeln!(
        out,
        "{}  \u{26a0} Hook {}{}: {}\x1b[0m",
        color, hook, attr_text, message
    )?;
    Ok(())
}

/// 成功したフックの出力が利用者への案内（`systemMessage`）なら、その本文を返す。
///
/// 実データでは SessionStart フックが `{"systemMessage": "..."}` を返していて、生の JSON が
/// 警告の色で、先頭 100 文字だけ出ていた。案内は利用者が読むための文なので、本文を
/// 取り出して出す。実行を止める指示（`continue:false` / `decision:"block"`）を伴うものは、
/// 案内ではなく止めた事実が要点なので、従来どおり警告として出力を見せる。
fn hook_system_message(output: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(output.trim()).ok()?;
    if value["continue"].as_bool() == Some(false) || value["decision"].as_str() == Some("block") {
        return None;
    }
    value["systemMessage"]
        .as_str()
        .filter(|message| !message.trim().is_empty())
        .map(str::to_string)
}

/// フックの出力が中身の無い JSON（`{}` / `[]`）だけか。
///
/// Claude Code のフックは標準出力へ JSON を返して動作を指示でき、`{}` は「指示なし」を表す。
/// 実データでは SessionStart フックの応答 28 件のうち 7 件が `{}\n` だけを出しており、
/// 成功しているのに、どの実行でも冒頭に `⚠ Hook SessionStart:startup (outcome:success,
/// exit:0): {}` という警告の行が出ていた。
fn is_empty_hook_json(text: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(serde_json::Value::Object(map)) => map.is_empty(),
        Ok(serde_json::Value::Array(items)) => items.is_empty(),
        _ => false,
    }
}
