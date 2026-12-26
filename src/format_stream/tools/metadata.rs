//! `tool_use_result` の top-level メタデータから、見落とすと判断材料を失うものだけ
//! 短い補足文字列として組み立てるモジュール。

use crate::format_stream::util::{
    first_string, format_byte_size, format_epoch_millis_clock, format_millis_as_seconds,
    format_number, normalize_model_name, truncate_inline, without_controls,
};

/// `tool_use_result` が object でなく文字列または text ブロック配列だった場合の要約。
/// 実データでは MCP ツール応答等が文字列、Context7 応答が
/// `[{"type":"text","text":"..."}]` の形で入る。
/// エラー文字列は content 側のサマリー（extract_tool_result_summary）と同文になり
/// 重複するため、呼び出し側は成功時に限って使う。
pub(crate) fn tool_result_string_summary(result: &serde_json::Value) -> Option<String> {
    let first_line = match result {
        serde_json::Value::String(text) => first_meaningful_result_line(text),
        serde_json::Value::Array(blocks) => blocks.iter().find_map(|block| {
            (block["type"].as_str() == Some("text"))
                .then(|| {
                    block["text"]
                        .as_str()
                        .and_then(first_meaningful_result_line)
                })
                .flatten()
        }),
        _ => None,
    }?;
    Some(format!("result:{first_line}"))
}

/// 空でない最初の行を短くしたもの。エスケープシーケンスだけの行は空とみなす。
fn first_meaningful_result_line(text: &str) -> Option<String> {
    without_controls(text)
        .lines()
        .map(|line| truncate_inline(line, 80))
        .find(|line| !line.is_empty())
}

/// `tool_result_meta` から、対象ツールが実行されなかった理由を抽出する。
///
/// 実データでは `[{ "id": "...", "non_execution_kind": "permission-rule" }]`
/// の形で入り、`tool_result.content` だけでは構造化された未実行理由を追跡できない。
pub(crate) fn tool_result_meta_metadata(meta: &serde_json::Value, tool_use_id: &str) -> String {
    let Some(entries) = meta.as_array() else {
        return String::new();
    };
    let Some(entry) = entries
        .iter()
        .find(|entry| entry["id"].as_str() == Some(tool_use_id))
    else {
        return String::new();
    };
    // 同じイベントに含まれる別のツールの拒否理由を混ぜない。
    [
        ("non_execution_kind", "not-executed"),
        ("refused_by", "refused-by"),
    ]
    .into_iter()
    .filter_map(|(key, label)| {
        let detail = truncate_inline(entry[key].as_str()?, 40);
        (!detail.is_empty()).then(|| format!("{label}:{detail}"))
    })
    .collect::<Vec<_>>()
    .join(", ")
}

/// `tool_use_result` の補足情報から、見落とすと判断材料を失うものだけ短く表示する。
pub(crate) fn tool_result_metadata(result: &serde_json::Value) -> String {
    let Some(obj) = result.as_object() else {
        return String::new();
    };

    let mut attrs = Vec::new();
    append_outcome_metadata(obj, &mut attrs);
    append_git_and_count_metadata(obj, &mut attrs);
    append_file_metadata(obj, &mut attrs);
    append_search_metadata(obj, &mut attrs);
    append_status_metadata(obj, &mut attrs);
    append_agent_metadata(obj, &mut attrs);
    append_task_metadata(result, obj, &mut attrs);
    append_runtime_metadata(obj, &mut attrs);
    append_background_metadata(obj, &mut attrs);

    attrs.join(", ")
}

fn append_outcome_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    if obj
        .get("truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("truncated".to_string());
    }
    if obj
        .get("interrupted")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("interrupted".to_string());
    }
    // 実出力は保存されていても、モデルの文脈へ渡されていない場合がある。
    // 完了マークだけではモデルがその内容を読めたように見えるため、明示されたときだけ示す。
    if obj
        .get("contentNotInModelContext")
        .and_then(|value| value.as_bool())
        == Some(true)
    {
        attrs.push("not-in-context".to_string());
    }
    // 結果が画像の場合、テキスト内容が表示されない理由を示すマーカーを出す
    // （実データでは Bash 結果等に isImage:false が常設されるため true のときだけ表示）。
    if obj
        .get("isImage")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("image".to_string());
    }
    if obj
        .get("success")
        .and_then(|value| value.as_bool())
        .is_some_and(|success| !success)
    {
        attrs.push("failed".to_string());
    }
    if let Some(error) = obj
        .get("error")
        .and_then(|value| value.as_str())
        .filter(|error| !error.is_empty())
    {
        attrs.push(format!("error:{}", truncate_inline(error, 70)));
    }
    if let Some(message) = obj
        .get("message")
        .and_then(|value| value.as_str())
        .filter(|message| !message.is_empty())
    {
        attrs.push(format!("message:{}", truncate_inline(message, 70)));
    }
    // Bash の実行結果は tool_result.content に短い完了文だけ入り、実出力は
    // top-level の stdout/stderr に分離されることがある。成功時でも判断材料を失わないよう
    // 先頭の有意な 1 行へ畳み込んで表示する。
    if let Some(stdout) = obj
        .get("stdout")
        .and_then(|value| value.as_str())
        .map(|stdout| truncate_inline(stdout, 70))
        .filter(|stdout| !stdout.is_empty())
    {
        attrs.push(format!("stdout:{stdout}"));
    }
    if let Some(stderr) = obj
        .get("stderr")
        .and_then(|value| value.as_str())
        .map(|stderr| truncate_inline(stderr, 70))
        .filter(|stderr| !stderr.is_empty())
    {
        attrs.push(format!("stderr:{stderr}"));
    }
}

fn append_git_and_count_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    // Bash 経由の git commit など、git 操作が完了した事実は進捗上の重要なマイルストーン。
    // sha は短縮済み(7桁)、kind は committed / amended 等。
    if let Some(commit) = obj
        .get("gitOperation")
        .and_then(|value| value.get("commit"))
        .and_then(|value| value.as_object())
    {
        let sha = commit
            .get("sha")
            .and_then(|value| value.as_str())
            .map(|sha| truncate_inline(sha, 40))
            .unwrap_or_default();
        let kind = commit
            .get("kind")
            .and_then(|value| value.as_str())
            .map(|kind| truncate_inline(kind, 40))
            .unwrap_or_default();
        if !sha.is_empty() {
            let mut operation = format!("commit:{sha}");
            if !kind.is_empty() {
                operation.push_str(&format!(" {kind}"));
            }
            // 実ログの cherry-pick はブランチも返す。どこへ反映されたかを残す。
            if let Some(branch) = commit.get("branch").and_then(|value| value.as_str()) {
                let branch = truncate_inline(branch, 60);
                if !branch.is_empty() {
                    operation.push_str(&format!(" branch:{branch}"));
                }
            }
            attrs.push(operation);
        }
    }
    if let Some(limit) = obj.get("appliedLimit").and_then(|value| value.as_u64()) {
        attrs.push(format!("limit:{limit}"));
    }
    if let Some(files) = obj.get("numFiles").and_then(|value| value.as_u64()) {
        attrs.push(format!("files:{files}"));
    }
    if let Some(lines) = obj.get("numLines").and_then(|value| value.as_u64()) {
        attrs.push(format!("lines:{lines}"));
    }
}

fn append_file_metadata(obj: &serde_json::Map<String, serde_json::Value>, attrs: &mut Vec<String>) {
    // Edit/Write 系の実データでは top-level に filePath と structuredPatch が入る。
    // originalFile / oldString / newString は巨大になり得るため、完了行にはファイル名と
    // patch 規模だけを出して、どの編集が完了したかを短く追跡できるようにする。
    if let Some(file_path) = obj
        .get("filePath")
        .or_else(|| obj.get("file_path"))
        .and_then(|value| value.as_str())
        .filter(|path| !path.is_empty())
    {
        attrs.push(format!("file:{}", truncate_path_tail(file_path, 60)));
    }
    if let Some(summary) = structured_patch_summary(obj.get("structuredPatch")) {
        attrs.push(summary);
    }
    if let Some(summary) = bash_edit_diff_summary(obj.get("bashEditDiff")) {
        attrs.push(summary);
    }
    if obj
        .get("replaceAll")
        .or_else(|| obj.get("replace_all"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("replace_all".to_string());
    }
    // Claude Code がメモリ用ディレクトリの印を付けた Edit/Write 結果を区別する。
    // 実データでは false が常設されず true のときだけ現れるため、その場合のみ表示する。
    if obj
        .get("memdirStamped")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("memdir-stamped".to_string());
    }
    // 結果種別。実データ（94MB / 7 セッション）では "text"（通常の読み取り、69 件）/
    // "create"（新規作成、7 件）/ "file_unchanged"（3 件）が現れる。
    //
    // - `file_unchanged`: 前回読み取りから内容が変わっていないため本文が返らなかった
    //   ケース。パス情報も `file.filePath` に入れ子で入り top-level メタデータには何も
    //   出ないため、表示しないと通常の Read 成功と区別できない（サブエージェント出力を
    //   ポーリング中の Read が実は何も取得していない、という判断材料を失う）。
    // - `create`: Write が既存ファイルの上書きではなく新規作成だったケース。`file:` は
    //   どちらでも出るので、これが無いと上書きと区別できない。既存ファイルを潰したのか
    //   どうかは無人実行のレビューで最初に知りたい差。
    if let Some(kind) = obj.get("type").and_then(|value| value.as_str()) {
        match kind {
            "file_unchanged" => attrs.push("file-unchanged".to_string()),
            "create" => attrs.push("created".to_string()),
            _ => {}
        }
    }
    // Read は読み取り結果を file オブジェクトに格納する。部分読み取り（limit 指定や
    // ファイル途中までの読み取り）では numLines < totalLines となり、切り詰めの判断材料になる。
    // startLine が 2 行目以降なら件数だけでは実際の読み取り位置を失うため、範囲も表示する。
    if let Some(file) = obj.get("file").and_then(|value| value.as_object()) {
        if let Some(num_lines) = file.get("numLines").and_then(|value| value.as_u64())
            && let Some(total_lines) = file.get("totalLines").and_then(|value| value.as_u64())
            && total_lines > num_lines
        {
            let line_summary = file
                .get("startLine")
                .and_then(|value| value.as_u64())
                .filter(|start_line| *start_line > 1 && num_lines > 0)
                .and_then(|start_line| {
                    start_line
                        .checked_add(num_lines - 1)
                        .filter(|end_line| *end_line <= total_lines)
                        .map(|end_line| format!("{start_line}-{end_line}"))
                })
                .unwrap_or_else(|| num_lines.to_string());
            attrs.push(format!("lines:{line_summary}/{total_lines}"));
        }
        if file
            .get("truncatedByTokenCap")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            attrs.push("truncated:token-cap".to_string());
        }
    }
}

/// `results` の要素 1 つに含まれる検索結果の件数。
///
/// WebSearch の `results` は「検索 1 回分の結果（`content` に title / url の配列）」と「要約の
/// 文章（文字列）」が並ぶ。要素を数えると、何件見つかっても `results:2` のように出る。検索が
/// 失敗した回の `content` はエラーの object。`content` が本文の文字列（または無い）なら、要素
/// そのものが 1 件の結果。
fn search_hits(result: &serde_json::Value) -> usize {
    match result.get("content") {
        Some(serde_json::Value::Array(hits)) => hits.len(),
        Some(serde_json::Value::Object(_)) => 0,
        _ => usize::from(result.is_object()),
    }
}

fn append_search_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    if let Some(matches) = obj.get("matches").and_then(|value| value.as_array()) {
        // ToolSearch は matches 配列で結果を返す
        attrs.push(format!("matches:{}", matches.len()));
    } else if let Some(matches) = obj.get("numMatches").and_then(|value| value.as_u64()) {
        // Grep の count モードは matches 配列ではなく numMatches 整数で件数を返す
        attrs.push(format!("matches:{matches}"));
    }
    // --- Web ツール（WebSearch / WebFetch）の結果メタデータ ---
    // WebSearch: 検索結果件数 / 検索回数（複数時のみ）/ 所要時間（秒の float）
    if let Some(results) = obj.get("results").and_then(|value| value.as_array()) {
        let hits: usize = results.iter().map(search_hits).sum();
        attrs.push(format!("results:{hits}"));
    }
    if let Some(searches) = obj
        .get("searchCount")
        .and_then(|value| value.as_u64())
        .filter(|count| *count > 1)
    {
        attrs.push(format!("searches:{searches}"));
    }
    if let Some(seconds) = obj
        .get("durationSeconds")
        .and_then(|value| value.as_f64())
        .filter(|seconds| *seconds > 0.0)
    {
        // 既存の ms ベース duration 表示と表記を揃えるためミリ秒へ換算する
        attrs.push(format!(
            "duration:{}",
            format_millis_as_seconds((seconds * 1000.0) as u64)
        ));
    }
    // WebFetch: HTTP ステータスコード（+ codeText）と応答サイズ
    if let Some(code) = obj.get("code").and_then(|value| value.as_u64()) {
        if let Some(code_text) = obj
            .get("codeText")
            .and_then(|value| value.as_str())
            .filter(|text| !text.is_empty())
        {
            attrs.push(format!("http:{code} {}", truncate_inline(code_text, 60)));
        } else {
            attrs.push(format!("http:{code}"));
        }
    }
    if let Some(bytes) = obj.get("bytes").and_then(|value| value.as_u64()) {
        attrs.push(format!("bytes:{}", format_byte_size(bytes)));
    }
    if let Some(mode) = obj
        .get("mode")
        .and_then(|value| value.as_str())
        .filter(|mode| !mode.is_empty())
    {
        attrs.push(format!("mode:{}", truncate_inline(mode, 40)));
    }
    if let Some(deferred) = obj
        .get("total_deferred_tools")
        .and_then(|value| value.as_u64())
    {
        attrs.push(format!("deferred:{deferred}"));
    }
    if let Some(command_name) = obj
        .get("commandName")
        .and_then(|value| value.as_str())
        .filter(|name| !name.is_empty())
    {
        attrs.push(format!("command:{}", truncate_inline(command_name, 60)));
    }
    // Workflow: 起動したワークフロー名。どのワークフローが走ったかの判断材料になる。
    // runId は内部識別子でユーザ操作に使えないため出さず、name のみ表示する。
    if let Some(name) = obj
        .get("workflowName")
        .and_then(|value| value.as_str())
        .filter(|name| !name.is_empty())
    {
        attrs.push(format!("workflow:{}", truncate_inline(name, 50)));
    }
    if let Some(content) = obj
        .get("structuredContent")
        .and_then(|value| value.get("content"))
        .and_then(|value| value.as_str())
        .filter(|content| !content.is_empty())
    {
        attrs.push(format!("structured:{}", truncate_inline(content, 70)));
    }
    // Skill / Agent の許可ツール件数。件数のみ表示し、具体的なツール名は冗長になるため省略する。
    if let Some(allowed) = obj.get("allowedTools").and_then(|value| value.as_array())
        && !allowed.is_empty()
    {
        attrs.push(format!("allowed-tools:{}", allowed.len()));
    }
}

fn append_status_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    if let Some(change) = obj.get("statusChange").and_then(|value| value.as_object()) {
        let from = change
            .get("from")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let to = change
            .get("to")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if !from.is_empty() && !to.is_empty() {
            attrs.push(format!(
                "status:{}->{}",
                truncate_inline(from, 30),
                truncate_inline(to, 30)
            ));
        }
    }
    // TaskUpdate の updatedFields: 変更されたフィールド一覧。
    // status は statusChange と重複するため除外し、残りがあるときだけ表示する。
    // 実データでは 98% が ["status"] 単独であり、フィルタ後の表示頻度は十分低い。
    if let Some(fields) = obj.get("updatedFields").and_then(|value| value.as_array()) {
        let mut non_status: Vec<&str> = fields
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "status")
            .collect();
        non_status.sort();
        non_status.dedup();
        if !non_status.is_empty() {
            attrs.push(format!(
                "updated:{}",
                truncate_inline(&non_status.join(","), 100)
            ));
        }
    }
}

fn append_agent_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    // ListAgents の listing は「見出し + 2 空白で始まるエージェント行」の文字列。
    // 実データでは結果本文と完全に重複するため本文は再表示せず、行数だけを補足する。
    if let Some(listing) = obj
        .get("listing")
        .and_then(|value| value.as_str())
        .filter(|listing| !listing.is_empty())
    {
        let agent_count = listing
            .lines()
            .filter(|line| line.starts_with("  ") && !line.trim().is_empty())
            .count();
        if agent_count > 0 {
            attrs.push(format!("agents:{agent_count}"));
        }
    }
    // Agent を `run_in_background:true` で起動したときの async-launched 応答。
    // 同期実行の Agent 結果には isAsync が無いため、フィールド存在で判定する。
    if obj
        .get("isAsync")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("async".to_string());
    }
    // 非同期 Agent の起動結果で返る識別子。後続の SendMessage の recipient や
    // resumedAgentId と同じ値なので、起動と再開・送信をログ上で対応付けられる。
    if let Some(agent_id) = obj
        .get("agentId")
        .and_then(|value| value.as_str())
        .filter(|agent_id| !agent_id.is_empty())
    {
        attrs.push(format!("agent-id:{}", truncate_inline(agent_id, 40)));
    }
    // 送信の受け付けと、受信側の Agent に届いたことを区別する。
    if obj.get("queuedForAgent").and_then(|value| value.as_bool()) == Some(true) {
        attrs.push("queued-for-agent".to_string());
    }
    // SendMessage が停止中の Agent を再開した場合に返る識別子。
    if let Some(agent_id) = obj
        .get("resumedAgentId")
        .and_then(|value| value.as_str())
        .filter(|agent_id| !agent_id.is_empty())
    {
        attrs.push(format!("resumed-agent:{}", truncate_inline(agent_id, 40)));
    }
    // Agent: 起動したサブエージェント種別（どのエージェントが実行したかの文脈）。
    if let Some(agent_type) = obj
        .get("agentType")
        .and_then(|value| value.as_str())
        .filter(|agent_type| !agent_type.is_empty())
    {
        attrs.push(format!("agent:{}", truncate_inline(agent_type, 40)));
    }
    // Skill / Agent が解決したモデル名（モデルによりトークン消費が変わるため判断材料になる）。
    if let Some(model) = obj
        .get("resolvedModel")
        .and_then(|value| value.as_str())
        .filter(|model| !model.is_empty())
    {
        let model = normalize_model_name(model);
        if !model.is_empty() {
            attrs.push(format!("model:{}", truncate_inline(model, 30)));
        }
    }
    if let Some(ms) = obj.get("totalDurationMs").and_then(|value| value.as_u64()) {
        attrs.push(format!("duration:{}", format_millis_as_seconds(ms)));
    } else if let Some(ms) = obj.get("durationMs").and_then(|value| value.as_u64()) {
        attrs.push(format!("duration:{}", format_millis_as_seconds(ms)));
    }
    if let Some(tokens) = obj.get("totalTokens").and_then(|value| value.as_u64()) {
        attrs.push(format!("tokens:{}", format_number(tokens)));
    }
    if let Some(count) = obj
        .get("totalToolUseCount")
        .and_then(|value| value.as_u64())
    {
        attrs.push(format!("tools:{count}"));
    }
    // Agent/Task の toolStats からサブエージェントの編集行数を表示する。
    // 他のメタデータには無い固有情報のため、加除いずれかが非ゼロのときだけ出す。
    if let Some(stats) = obj.get("toolStats").and_then(|value| value.as_object()) {
        let added = stats
            .get("linesAdded")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        let removed = stats
            .get("linesRemoved")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        if added > 0 || removed > 0 {
            attrs.push(format!("edits:+{added}/-{removed}"));
        }
    }
    if let Some(tasks) = obj.get("tasks").and_then(|value| value.as_array()) {
        attrs.push(format!("tasks:{}", tasks.len()));
    }
}

fn append_task_metadata(
    result: &serde_json::Value,
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    // 入れ子 `task` が有効な id を持つときだけ top-level の taskId/task_id を抑止する。
    // contains_key だと `task:null` / `task:{}` でも真になり、下の as_object 経由の
    // 表示も発火しないため top-level の task id を取りこぼしていた。
    let nested_task_has_id = obj
        .get("task")
        .and_then(|value| value.as_object())
        .and_then(|task| task.get("id"))
        .and_then(|id| id.as_str())
        .is_some_and(|id| !id.is_empty());
    if !nested_task_has_id {
        let task_id = first_string(result, &["taskId", "task_id"]);
        if !task_id.is_empty() {
            attrs.push(format!("task:{}", truncate_inline(task_id, 40)));
        }
    }
    let task_type = first_string(result, &["taskType", "task_type"]);
    if !task_type.is_empty() {
        attrs.push(format!("task-type:{}", truncate_inline(task_type, 40)));
    }
    if let Some(task) = obj.get("task").and_then(|value| value.as_object()) {
        let id = task
            .get("id")
            .and_then(|value| value.as_str())
            .map(|id| truncate_inline(id, 40))
            .unwrap_or_default();
        let subject = task
            .get("subject")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if !id.is_empty() && !subject.is_empty() {
            attrs.push(format!("task:{id} {}", truncate_inline(subject, 40)));
        } else if !id.is_empty() {
            attrs.push(format!("task:{id}"));
        }
    }
}

fn append_runtime_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    if let Some(status) = obj
        .get("retrieval_status")
        .and_then(|value| value.as_str())
        .filter(|status| !status.is_empty())
    {
        attrs.push(format!("retrieval:{}", truncate_inline(status, 40)));
    }
    if obj
        .get("outputFile")
        .and_then(|value| value.as_str())
        .is_some_and(|path| !path.is_empty())
    {
        if obj
            .get("canReadOutputFile")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            attrs.push("output-file:readable".to_string());
        } else {
            attrs.push("output-file".to_string());
        }
    }
    if let Some(timeout) = obj.get("timeoutMs").and_then(|value| value.as_u64()) {
        attrs.push(format!("timeout:{}", format_millis_as_seconds(timeout)));
    }
    if let Some(timeout) = obj.get("timedOutAfterMs").and_then(|value| value.as_u64()) {
        // コマンド自体はバックグラウンドで継続するため、実行失敗ではなく待機期限として表示する。
        attrs.push(format!(
            "wait-timeout:{}",
            format_millis_as_seconds(timeout)
        ));
    }
    if obj
        .get("persistent")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("persistent".to_string());
    }
    if obj
        .get("userModified")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("user-modified".to_string());
    }
    if obj
        .get("staleRecovered")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        // Edit が古い読み取り状態から自動回復した事実は、競合調査の判断材料になる。
        attrs.push("stale-recovered".to_string());
    }
    if let Some(hint) = obj
        .get("staleReadFileStateHint")
        .and_then(|value| value.as_str())
        .filter(|hint| !hint.is_empty())
    {
        attrs.push(format!("stale-read:{}", truncate_inline(hint, 70)));
    }
}

fn append_background_metadata(
    obj: &serde_json::Map<String, serde_json::Value>,
    attrs: &mut Vec<String>,
) {
    if obj
        .get("assistantAutoBackgrounded")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        attrs.push("auto-backgrounded".to_string());
    }
    if let Some(task_id) = obj
        .get("backgroundTaskId")
        .and_then(|value| value.as_str())
        .filter(|task_id| !task_id.is_empty())
    {
        attrs.push(format!("background:{}", truncate_inline(task_id, 40)));
    }
    if let Some(hint) = obj
        .get("backgroundCwdHint")
        .and_then(|value| value.as_str())
        .filter(|hint| !hint.is_empty())
    {
        attrs.push(format!("cwd-hint:{}", truncate_inline(hint, 70)));
    }
    if obj
        .get("wasClamped")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        if let Some(delay) = obj
            .get("clampedDelaySeconds")
            .and_then(|value| value.as_u64())
        {
            attrs.push(format!("clamped:{delay}s"));
        } else {
            attrs.push("clamped".to_string());
        }
    }
    if obj
        .get("persistedOutputPath")
        .and_then(|value| value.as_str())
        .is_some_and(|path| !path.is_empty())
    {
        if let Some(size) = obj
            .get("persistedOutputSize")
            .and_then(|value| value.as_u64())
        {
            attrs.push(format!("persisted-output:{}", format_byte_size(size)));
        } else {
            attrs.push("persisted-output".to_string());
        }
    } else if let Some(size) = obj
        .get("persistedOutputSize")
        .and_then(|value| value.as_u64())
    {
        attrs.push(format!("output:{}", format_byte_size(size)));
    }
    if let Some(scheduled) = obj
        .get("scheduledFor")
        .and_then(|value| value.as_i64())
        .and_then(format_epoch_millis_clock)
    {
        attrs.push(format!("scheduled:{scheduled}"));
    }
    if let Some(interpretation) = obj
        .get("returnCodeInterpretation")
        .and_then(|value| value.as_str())
        .filter(|interpretation| !interpretation.is_empty())
    {
        attrs.push(format!("return:{}", truncate_inline(interpretation, 50)));
    }
}

/// hunk 配列の追加・削除行数を数える。
///
/// `lines` は hunk 内の行だけを保持しファイルヘッダーを含まないため、`+` / `-` で
/// 始まる全行を加除として数える。これにより、内容自体が `++` / `--` で始まる行が
/// diff 上で `+++` / `---` になっても過少計上しない。
fn count_hunk_lines(hunks: &[serde_json::Value]) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for hunk in hunks {
        let Some(lines) = hunk.get("lines").and_then(|value| value.as_array()) else {
            continue;
        };
        for line in lines {
            let Some(line) = line.as_str() else {
                continue;
            };
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                removed += 1;
            }
        }
    }
    (added, removed)
}

fn structured_patch_summary(value: Option<&serde_json::Value>) -> Option<String> {
    let hunks = value?.as_array()?;
    if hunks.is_empty() {
        return None;
    }

    let (added, removed) = count_hunk_lines(hunks);
    let hunk_label = if hunks.len() == 1 { "hunk" } else { "hunks" };
    Some(format!(
        "patch:{} {hunk_label} +{added}/-{removed}",
        hunks.len()
    ))
}

/// `bashEditDiff` から、Bash 経由で書き換わったファイルの規模をまとめる。
///
/// `sed -i` / `cargo fmt` / `depup` / スクリプト経由の書き換えは Edit/Write を
/// 通らないため、`filePath` も `structuredPatch` も出ず、完了行に痕跡が 1 つも
/// 残らない（実データでは Bash 結果 102 件が `bashEditDiff` を持ち、うち 36 件が
/// 実際にファイルを変更していた）。無人実行で「いつの間にかファイルが変わって
/// いる」理由を追う手掛かりが消えるため、`vcs_state_changed` を表示するのと同じ
/// 理由でここも出す。
///
/// 件数は `changedFiles`（変更された全ファイル）を正とし、加除行数は `files`
/// （hunk を持つ詳細分）から数える。`moreFiles` が非ゼロなら詳細が間引かれて
/// いるので、加除が一部しか数えられていないことを `(+N more)` で明示する。
fn bash_edit_diff_summary(value: Option<&serde_json::Value>) -> Option<String> {
    let diff = value?.as_object()?;
    let files = diff.get("files").and_then(|value| value.as_array())?;
    if files.is_empty() {
        // 加除行数の詳細（`files` の hunk）が省かれていても、`changedFiles` に載った変更は
        // 残す。実データでは `mv src/highlight_legacy.rs /tmp/…` が
        // `{"files":[],"moreFiles":1,"changedFiles":["…/highlight_legacy.rs"]}` を返し、
        // 追跡中のファイルが消えたのに完了行に痕跡が残らなかった。`changedFiles` も無い
        // 応答（実データの大半）は従来どおり何も出さない。
        let paths: Vec<&str> = diff
            .get("changedFiles")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
            .filter_map(|path| path.as_str())
            .filter(|path| !path.is_empty())
            .collect();
        return match paths.as_slice() {
            [] => None,
            [path] => Some(format!(
                "bash-edits:{} (diff omitted)",
                truncate_path_tail(path, 60)
            )),
            paths => Some(format!("bash-edits:{} files (diff omitted)", paths.len())),
        };
    }

    let mut added = 0usize;
    let mut removed = 0usize;
    for file in files {
        if let Some(hunks) = file.get("hunks").and_then(|value| value.as_array()) {
            let (a, r) = count_hunk_lines(hunks);
            added += a;
            removed += r;
        }
    }

    let changed = diff
        .get("changedFiles")
        .and_then(|value| value.as_array())
        .map(|paths| paths.len())
        .filter(|count| *count > 0)
        .unwrap_or(files.len());
    let more = diff
        .get("moreFiles")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    let more_text = if more > 0 {
        format!(" (+{more} more)")
    } else {
        String::new()
    };

    // 1 ファイルだけならパスそのものを出す。Edit の `file:<path>` と同じ粒度で
    // 「どこが変わったか」が分かる。
    if changed == 1
        && let Some(path) = files
            .first()
            .and_then(|file| file.get("filePath"))
            .and_then(|value| value.as_str())
            .filter(|path| !path.is_empty())
    {
        return Some(format!(
            "bash-edits:{} +{added}/-{removed}",
            truncate_path_tail(path, 60)
        ));
    }

    let file_label = if changed == 1 { "file" } else { "files" };
    Some(format!(
        "bash-edits:{changed} {file_label} +{added}/-{removed}{more_text}"
    ))
}

fn truncate_path_tail(path: &str, max_chars: usize) -> String {
    // パスも外部入力（Bash で触れたファイル名は `changedFiles` にそのまま出る）。ほかの結果
    // メタデータと同じく制御文字を除いて 1 行にしてから、末尾を残して切る。素通しにしていた頃は、
    // 改行や ESC を含むファイル名で完了行が割れ、画面消去や OSC が端末を操作し得た。
    let path = truncate_inline(path, usize::MAX);
    let path = path.as_str();
    let char_count = path.chars().count();
    if char_count <= max_chars {
        return path.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }

    let keep = max_chars - 3;
    let mut tail = path.chars().rev().take(keep).collect::<Vec<_>>();
    tail.reverse();
    format!("...{}", tail.into_iter().collect::<String>())
}
