//! `handle_system_event` の system イベント表示テスト。
//! 特にフック診断（`hook_response` / `hook_progress` / `hook_started`）の
//! 表示・非表示の分岐を、実データ構造に即して固定する。

use crate::format_stream::system::handle_system_event;

/// system イベント JSON を `handle_system_event` に通し、出力文字列を返す。
fn render(json: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    let mut buf = Vec::new();
    handle_system_event(&v, &mut buf, &mut std::collections::HashMap::new()).unwrap();
    String::from_utf8(buf).unwrap()
}

#[test]
fn task_notification_uses_top_level_duration_for_all_terminal_states() {
    for status in ["completed", "failed", "stopped"] {
        let event = serde_json::json!({
            "subtype": "task_notification", "status": status, "duration_ms": 65_999
        });
        let output = render(&event.to_string());
        assert!(output.contains("(1m 5s)"), "{status}: {output}");
    }
}

#[test]
fn task_notification_prefers_valid_usage_duration_and_keeps_token_count() {
    for (nested, expected) in [
        (serde_json::json!(0), "(0m 0s, 12 tokens)"),
        (serde_json::json!("unknown"), "(1m 0s, 12 tokens)"),
    ] {
        let event = serde_json::json!({
            "subtype": "task_notification", "status": "completed", "duration_ms": 60_000,
            "usage": {"duration_ms": nested, "total_tokens": 12}
        });
        let output = render(&event.to_string());
        assert!(output.contains(expected), "{output}");
    }
}

#[test]
fn permission_denied_shows_the_structured_reason_and_agent() {
    // ツール完了のエラー本文には、無人実行で承認できなかった理由が含まれない。
    let out = render(
        r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"tool_1","agent_id":"agent_1","decision_reason_type":"asyncAgent","decision_reason":"Permission prompts are not available in this context","message":"Permission to use Bash has been denied. Long guidance follows."}"#,
    );
    assert!(out.contains("Permission denied: Bash @agent_1 (asyncAgent)"));
    assert!(out.contains("Permission prompts are not available in this context"));
    assert!(!out.contains("Long guidance"));
    assert_eq!(out.lines().count(), 1);
}

#[test]
fn permission_denied_falls_back_to_message_when_reason_is_blank() {
    let out = render(
        r#"{"type":"system","subtype":"permission_denied","tool_name":"Edit","decision_reason":" \n ","message":"The edit was denied"}"#,
    );
    assert!(out.contains("Permission denied: Edit: The edit was denied"));
    assert!(!out.contains('@'));
}

#[test]
fn permission_denied_without_optional_fields_still_reports_the_denial() {
    let out = render(r#"{"type":"system","subtype":"permission_denied"}"#);
    assert!(out.contains("Permission denied: ?"));
    assert!(!out.contains("null"));
}

#[test]
fn permission_denied_normalizes_and_bounds_each_field() {
    let value = serde_json::json!({
        "type": "system",
        "subtype": "permission_denied",
        "tool_name": "Bash\r\ncommand",
        "agent_id": "調査\nエージェント",
        "decision_reason_type": "rule\nmatch",
        "decision_reason": "理由\n".repeat(200),
    });
    let out = render(&value.to_string());
    assert!(out.contains("Bash command @調査 エージェント (rule match)"));
    assert!(out.contains("..."));
    assert_eq!(out.lines().count(), 1);
    assert!(out.chars().count() < 240);
}

#[test]
fn permission_denied_ignores_non_string_optional_fields() {
    let out = render(
        r#"{"type":"system","subtype":"permission_denied","tool_name":false,"agent_id":42,"decision_reason_type":[],"decision_reason":{},"message":null}"#,
    );
    assert!(out.contains("Permission denied: ?"));
    assert!(!out.contains('@'));
}

#[test]
fn compact_boundary_shows_the_actual_token_reduction() {
    // 実ログの自動圧縮イベントと同じフィールド構造。
    let out = render(
        r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":967397,"post_tokens":17174,"cumulative_dropped_tokens":950223,"duration_ms":97065}}"#,
    );
    assert!(out.contains("Context compacted (auto)"));
    assert!(out.contains("967,397 \u{2192} 17,174 tokens"));
    assert!(out.contains("97.1s"));
    assert!(!out.contains("950,223"), "累積値を今回分と誤表示しない");
}

#[test]
fn compact_boundary_without_measurements_is_silent() {
    let out = render(
        r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto"}}"#,
    );
    assert!(out.is_empty());
}

#[test]
fn hook_success_without_output_is_silent() {
    // 成功し出力も無いフックはノイズになるため非表示。
    // 実データ例: {"subtype":"hook_response","hook_name":"PostToolUse",
    //              "output":"","outcome":"success","exit_code":0}
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"PostToolUse","output":"","outcome":"success","exit_code":0}"#,
    );
    assert!(
        out.is_empty(),
        "成功・出力なしフックは非表示のはず: {out:?}"
    );
}

#[test]
fn hook_failure_is_shown_even_without_output() {
    // outcome が success 以外なら、出力が無くても失敗として表示する。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"PreToolUse","output":"","outcome":"blocked","exit_code":2}"#,
    );
    assert!(out.contains("Hook"), "失敗フックは表示されるはず: {out:?}");
    assert!(out.contains("PreToolUse"));
    assert!(out.contains("blocked"));
}

#[test]
fn hook_nonzero_exit_is_shown() {
    // outcome が success でも exit_code が非0なら失敗として表示する。
    let out = render(
        r#"{"type":"system","subtype":"hook_progress","hook_name":"Stop","output":"","outcome":"success","exit_code":1}"#,
    );
    assert!(out.contains("Hook"));
    assert!(out.contains("exit:1"));
}

#[test]
fn hook_with_stderr_is_shown() {
    // 出力（stderr）があるフックは成功でも表示する。
    let out = render(
        r#"{"type":"system","subtype":"hook_progress","hook_name":"Stop","stderr":"deprecated API","outcome":"success","exit_code":0}"#,
    );
    assert!(out.contains("Hook"));
    assert!(out.contains("deprecated API"));
}

#[test]
fn hook_response_with_empty_output_falls_back_to_stderr() {
    // 実データの hook_response は output / stdout / stderr を常に持ち、
    // 失敗時は stderr にだけ内容が入る。旧実装（first_string）は「文字列であれば
    // 空文字でも確定」する仕様のため output:"" を採用してしまい、最も診断が
    // 欲しい失敗時に本文が丸ごと落ちて "no output" にしかならなかった。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"Stop:git-sc","output":"","stdout":"","stderr":"fatal: could not read Username","exit_code":1,"outcome":"error"}"#,
    );
    assert!(
        out.contains("fatal: could not read Username"),
        "stderr の内容が表示されるはず: {out:?}"
    );
    assert!(out.contains("Stop:git-sc"), "{out:?}");
    assert!(out.contains("outcome:error"), "{out:?}");
    assert!(out.contains("exit:1"), "{out:?}");
    assert!(
        !out.contains("no output"),
        "stderr があるのに no output 表示になってはいけない: {out:?}"
    );
}

#[test]
fn hook_response_with_empty_output_and_stderr_falls_back_to_stdout() {
    // output / stderr の両方が空でも stdout に内容があればそこまで辿る。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"PostToolUse","output":"","stderr":"","stdout":"formatted 3 files","outcome":"success","exit_code":0}"#,
    );
    assert!(out.contains("formatted 3 files"), "{out:?}");
}

#[test]
fn hook_output_takes_priority_over_stderr() {
    // 空文字スキップ後もキー順（output → stderr → stdout）の優先度は変わらない。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"Stop","output":"primary","stderr":"secondary","stdout":"tertiary","outcome":"success","exit_code":0}"#,
    );
    assert!(out.contains("primary"), "{out:?}");
    assert!(!out.contains("secondary"), "{out:?}");
    assert!(!out.contains("tertiary"), "{out:?}");
}

#[test]
fn hook_success_with_an_empty_json_object_is_silent() {
    // 実データ: SessionStart フックが `{}`（指示なし）だけを返した成功。毎回の冒頭に
    // `⚠ Hook SessionStart:startup (outcome:success, exit:0): {}` が出ていた。
    for output in [r#""{}\n""#, r#""  [ ] ""#] {
        let out = render(&format!(
            r#"{{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","hook_event":"SessionStart","output":{output},"stdout":{output},"stderr":"","exit_code":0,"outcome":"success"}}"#
        ));
        assert!(out.is_empty(), "{output}: {out:?}");
    }
}

#[test]
fn hook_with_an_empty_json_object_still_shows_its_stderr_or_failure() {
    // 中身の無い JSON を読み飛ばしても、stderr の診断や失敗は落とさない。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","output":"{}\n","stdout":"{}\n","stderr":"cache is stale","exit_code":0,"outcome":"success"}"#,
    );
    assert!(out.contains("cache is stale"), "{out:?}");
    let failed = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"Stop","output":"{}","stdout":"{}","stderr":"","exit_code":1,"outcome":"error"}"#,
    );
    assert!(failed.contains("outcome:error"), "{failed:?}");
    assert!(
        failed.contains(": {}"),
        "失敗時は出力をそのまま残す: {failed:?}"
    );
    // 中身のある JSON は従来どおり表示する。
    let decision = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","output":"{\"additionalContext\":\"x\"}","stdout":"","stderr":"","exit_code":0,"outcome":"success"}"#,
    );
    assert!(decision.contains("additionalContext"), "{decision:?}");
}

#[test]
fn hook_name_empty_falls_back_to_hook_event() {
    // hook 名も同じ空文字スキップが必要。hook_name:"" が常設される実データで
    // フック種別が空欄になるのを防ぐ。
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"","hook_event":"SessionStart","output":"","stderr":"boom","outcome":"error","exit_code":1}"#,
    );
    assert!(out.contains("SessionStart"), "{out:?}");
    assert!(out.contains("boom"), "{out:?}");
}

#[test]
fn hook_names_and_outcomes_are_shown_as_short_plain_text() {
    let long = "x".repeat(5_000);
    let out = render(
        &serde_json::json!({
            "type": "system",
            "subtype": "hook_response",
            "hook_name": format!("Stop\x1b]0;evil\n{long}"),
            "outcome": format!("er\x1b[2Jror{long}"),
            "output": "boom",
            "exit_code": 1,
        })
        .to_string(),
    );
    assert!(out.contains("Hook Stop xxx"), "{out:?}");
    assert!(out.contains("outcome:errorxxx"), "{out:?}");
    assert!(out.contains("boom"), "{out:?}");
    assert!(!out.contains("evil"), "{out:?}");
    assert_eq!(out.trim_end().lines().count(), 1, "{out:?}");
    assert!(out.chars().count() < 250, "{out:?}");
}

#[test]
fn hook_started_is_ignored() {
    // hook_started は開始通知で出力を伴わないため無視する。
    let out = render(r#"{"type":"system","subtype":"hook_started","hook_name":"PostToolUse"}"#);
    assert!(out.is_empty(), "hook_started は無視されるはず: {out:?}");
}

#[test]
fn api_retry_with_error_shows_error_text() {
    let out = render(
        r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"error":"Overloaded","error_status":529}"#,
    );
    assert!(out.contains("API retry 2/10: Overloaded (529)"), "{out:?}");
}

#[test]
fn api_retry_without_error_omits_unknown_placeholder() {
    // 実データには error フィールドの無い api_retry がある。
    // 旧実装は "API retry 1/10: unknown" と表示し、"unknown" が
    // エラー名のように見えていた（実ログで確認）。
    let out = render(r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10}"#);
    assert!(out.contains("API retry 1/10"), "{out:?}");
    assert!(!out.contains("unknown"), "{out:?}");
    assert!(!out.contains("1/10:"), "{out:?}");
}

#[test]
fn model_refusal_fallback_shows_models_and_category_without_content() {
    let out = render(
        r#"{"type":"system","subtype":"model_refusal_fallback","original_model":"claude-fable-5","fallback_model":"claude-opus-4-8[1m]","api_refusal_category":"cyber","content":"拒否された本文","api_refusal_explanation":"長い説明"}"#,
    );
    assert!(out.contains("Model refusal fallback"));
    assert!(out.contains("claude-fable-5"));
    assert!(out.contains("claude-opus-4-8"));
    assert!(!out.contains("[1m]"), "{out:?}");
    assert!(out.contains("category:cyber"));
    assert!(!out.contains("拒否された本文"));
    assert!(!out.contains("長い説明"));
}

/// `init` はモデル・CLI バージョン・権限モードを 1 行で表示する。
/// これらは他のどのイベントにも現れず、以前は `init` を丸ごと無視していたため
/// CLI バージョンと `bypassPermissions` で走ったかどうかが完全に失われていた。
#[test]
fn init_shows_model_version_and_permission_mode() {
    let out = render(
        r#"{"type":"system","subtype":"init","model":"claude-opus-5[1m]","claude_code_version":"2.1.220","permissionMode":"bypassPermissions","cwd":"/repo","session_id":"s1"}"#,
    );
    assert!(out.contains("Session claude-opus-5"), "{out:?}");
    assert!(!out.contains("[1m]"), "{out:?}");
    assert!(out.contains("v2.1.220"), "{out:?}");
    assert!(out.contains("bypassPermissions"), "{out:?}");
}

/// version / permissionMode が無くてもモデルだけで表示する（属性の括弧は付けない）。
#[test]
fn init_with_model_only_omits_attribute_parentheses() {
    let out = render(r#"{"type":"system","subtype":"init","model":"claude-fable-5"}"#);
    assert!(out.contains("Session claude-fable-5"), "{out:?}");
    assert!(!out.contains('('), "{out:?}");
}

/// モデルが無く属性だけある場合は "?" で埋めて属性を表示する。
#[test]
fn init_without_model_falls_back_to_question_mark() {
    let out = render(
        r#"{"type":"system","subtype":"init","claude_code_version":"2.1.218","permissionMode":"default"}"#,
    );
    assert!(out.contains("Session ? (v2.1.218, default)"), "{out:?}");
}

/// 表示材料が何も無い init は行を出さない（session_id / cwd だけの形）。
#[test]
fn init_without_display_fields_writes_nothing() {
    let out = render(r#"{"type":"system","subtype":"init","session_id":"s1","cwd":"/repo"}"#);
    assert!(out.is_empty(), "{out:?}");
}

// --- task_updated: 失敗理由とバックグラウンド移行 ---

/// 失敗 patch の error（実データの主要な失敗原因）を表示する。
#[test]
fn task_updated_failed_shows_patch_error() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"failed","end_time":1785433765926,"error":"Agent terminated early due to an API error: API Error: Connection closed mid-response."}}"#,
    );
    assert!(out.contains("Task failed"), "{out:?}");
    assert!(
        out.contains("Connection closed mid-response"),
        "失敗理由を表示すべき: {out:?}"
    );
}

/// killed も失敗系として error を併記する。
#[test]
fn task_updated_killed_shows_patch_error() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"killed","error":"stopped by user"}}"#,
    );
    assert!(out.contains("Task killed"), "{out:?}");
    assert!(out.contains("stopped by user"), "{out:?}");
}

/// error が無い失敗 patch は対象と状態だけを表示し、空のエラー区切りを付けない。
#[test]
fn task_updated_failed_without_error_keeps_short_form() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"failed","end_time":1785433765926}}"#,
    );
    assert_eq!(super::strip_ansi(&out).trim(), "❌ Task failed (task:a1)");
}

/// 空文字の error は付けない。
#[test]
fn task_updated_failed_with_empty_error_keeps_short_form() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"failed","error":""}}"#,
    );
    assert_eq!(super::strip_ansi(&out).trim(), "❌ Task failed (task:a1)");
}

/// status を伴わない is_backgrounded patch は「バックグラウンド移行」として表示する。
/// これ以降タスクの出力がインラインに出なくなる理由そのものになる。
#[test]
fn task_updated_backgrounded_is_reported() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"is_backgrounded":true}}"#,
    );
    assert!(out.contains("Task backgrounded"), "{out:?}");
}

/// is_backgrounded:false や未知フィールドのみの patch は何も出さない。
#[test]
fn task_updated_unknown_patch_writes_nothing() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"is_backgrounded":false,"end_time":1785433765926}}"#,
    );
    assert!(out.is_empty(), "{out:?}");
}

/// status がある場合は is_backgrounded より status を優先する。
#[test]
fn task_updated_status_takes_precedence_over_backgrounded() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"completed","is_backgrounded":true}}"#,
    );
    assert!(out.contains("Task completed"), "{out:?}");
    assert!(!out.contains("backgrounded"), "{out:?}");
}

/// 実 jsonl の `vcs_state_changed`（git hook による自動 push）。
/// main への push か作業ブランチへの push かで影響範囲が違うため branch も併記する。
#[test]
fn vcs_state_changed_shows_kind_and_branch() {
    let out = render(
        r#"{"type":"system","subtype":"vcs_state_changed","kind":"push","branch":"main","cwd":"/repo"}"#,
    );
    assert!(out.contains("VCS push (main)"), "{out:?}");
    // cwd は対象リポジトリと重複するため表示しない。
    assert!(!out.contains("/repo"), "{out:?}");
}

/// branch が無い（commit 等）場合は kind だけを表示する。
#[test]
fn vcs_state_changed_without_branch_shows_kind_only() {
    let out = render(r#"{"type":"system","subtype":"vcs_state_changed","kind":"commit"}"#);
    assert!(out.contains("VCS commit"), "{out:?}");
    assert!(!out.contains('('), "{out:?}");
}

/// kind が無い通知は表示しない。
#[test]
fn vcs_state_changed_without_kind_writes_nothing() {
    let out = render(r#"{"type":"system","subtype":"vcs_state_changed","branch":"main"}"#);
    assert!(out.is_empty(), "{out:?}");
}

/// 空文字の branch は括弧ごと省略する。
#[test]
fn vcs_state_changed_ignores_empty_branch() {
    let out =
        render(r#"{"type":"system","subtype":"vcs_state_changed","kind":"push","branch":""}"#);
    assert!(out.contains("VCS push"), "{out:?}");
    assert!(!out.contains('('), "{out:?}");
}

/// 巨大な commands_changed スナップショットは明示的に無視する（1 件で数百 KB）。
#[test]
fn commands_changed_writes_nothing() {
    let out = render(
        r#"{"type":"system","subtype":"commands_changed","commands":[{"name":"a","description":"x"}]}"#,
    );
    assert!(out.is_empty(), "{out:?}");
}

/// 入れ子起動（サブエージェントが起動したサブエージェント）は深さを添える。
/// 実 jsonl 20260904_090738/0001_depup の `spawn_depth:2` / `depth:3` より。
#[test]
fn task_started_shows_nested_spawn_depth() {
    let out = render(
        r#"{"type":"system","subtype":"task_started","description":"Audit Go go.mod handling","task_type":"local_agent","subagent_type":"general-purpose","spawn_depth":2,"is_backgrounded":true}"#,
    );
    assert!(out.contains("Audit Go go.mod handling"), "{out:?}");
    assert!(out.contains("general-purpose"), "{out:?}");
    assert!(out.contains("depth:2"), "{out:?}");
}

/// 深さ 1 は通常のトップレベル起動なので添えない（実データの 30 件が該当）。
#[test]
fn task_started_omits_top_level_spawn_depth() {
    let out = render(
        r#"{"type":"system","subtype":"task_started","description":"PHP/Composer バージョン仕様監査","task_type":"local_agent","subagent_type":"general-purpose","spawn_depth":1,"is_backgrounded":true}"#,
    );
    assert!(out.contains("(general-purpose)"), "{out:?}");
    assert!(!out.contains("depth:"), "{out:?}");
}

/// `is_backgrounded` は実データの local_agent で常に true のため表示しない。
/// 長時間 Bash の自動バックグラウンド移行は完了行の `assistantAutoBackgrounded`、
/// 明示的な背景起動は `Agent` ツール行の `run_in_background` で既に見えている。
#[test]
fn task_started_omits_backgrounded_flag() {
    let out = render(
        r#"{"type":"system","subtype":"task_started","description":"依存パッケージを最新化","task_type":"local_bash","is_backgrounded":true}"#,
    );
    assert!(out.contains("(local_bash)"), "{out:?}");
    assert!(!out.contains("background"), "{out:?}");
}

/// 深さも種別も無い形式では説明だけを出す（従来の表示を保つ）。
#[test]
fn task_started_without_type_shows_description_only() {
    let out = render(r#"{"type":"system","subtype":"task_started","description":"plain task"}"#);
    assert!(out.contains("plain task"), "{out:?}");
    assert!(!out.contains('('), "{out:?}");
}

/// サブエージェント発の background Bash は `owned_by_subagent:true` の `local_bash`
/// として届き（実データ 84 件）、`spawn_depth` を持たない（こちらは `local_agent`
/// 30 件だけ）。印を付けないと入れ子起動のコストが `depth:` からも漏れる。
#[test]
fn task_started_marks_subagent_owned_tasks_as_nested() {
    let out = render(
        r#"{"type":"system","subtype":"task_started","description":"Run the test suite","task_type":"local_bash","owned_by_subagent":true}"#,
    );
    assert!(out.contains("(local_bash, nested)"), "{out:?}");
}

/// トップレベル起動（`owned_by_subagent` 無し / false）には印を付けない。
#[test]
fn task_started_without_subagent_owner_is_not_nested() {
    let out = render(
        r#"{"type":"system","subtype":"task_started","description":"Run the test suite","task_type":"local_bash","owned_by_subagent":false}"#,
    );
    assert!(out.contains("(local_bash)"), "{out:?}");
    assert!(!out.contains("nested"), "{out:?}");
}

#[test]
fn task_updates_keep_the_description_of_each_parallel_task() {
    // 更新には説明が無いため、開始時の ID と突き合わせないと帰属が失われる。
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"Alpha task"}"#,
        r#"{"type":"system","subtype":"task_started","task_id":"task-b","description":"Beta task"}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-b","patch":{"status":"failed","error":"execution failed"}}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"completed"}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(
        out.contains("Task failed (Beta task): execution failed"),
        "{out}"
    );
    assert!(out.contains("Task completed (Alpha task)"), "{out}");
    assert!(!out.contains("Task failed (Alpha task)"), "{out}");
}

#[test]
fn task_progress_can_supply_a_missing_start_description() {
    let input = [
        r#"{"type":"system","subtype":"task_progress","task_id":"task-a","description":"Run the checks"}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"is_backgrounded":true}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(out.contains("Task backgrounded (Run the checks)"), "{out}");
}

#[test]
fn task_descriptions_survive_completion_notifications_and_blank_progress() {
    // 通知後の更新や、説明を持たない進捗でも対応表を消さない。
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"Keep this task"}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"task-a","status":"completed"}"#,
        r#"{"type":"system","subtype":"task_progress","task_id":"task-a","description":" \n "}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"completed"}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(out.contains("Task completed (Keep this task)"), "{out}");
}

#[test]
fn a_report_notification_is_headed_by_the_task_description() {
    // `summary_is_report: true` の summary はサブエージェントの最終報告の本文（実データ）。
    // 先頭 60 文字に切ると報告の書き出しだけが残り、どのタスクが終わったか分からない。
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","session_id":"s1","description":"Review the help entries","task_type":"local_agent"}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"task-a","session_id":"s1","status":"completed","summary":"Task done: I checked the 260 existing entries against the official text.\n\n**11 fixes:**\n- `instructions`: reserved","summary_is_report":true,"usage":{"total_tokens":259891,"tool_uses":40,"duration_ms":429000}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    let done = out.lines().find(|line| line.contains('\u{2705}')).unwrap();
    assert!(done.contains("Review the help entries"), "{done}");
    assert!(
        !done.contains("Task done"),
        "報告の本文は見出しにしない: {done}"
    );
    assert!(done.contains("259,891 tokens"), "{done}");
}

#[test]
fn a_report_notification_without_a_known_task_keeps_the_report_head() {
    // 開始を含まない抜粋ログでは説明が分からないので、従来どおり本文の先頭を出す。
    // 別セッションの同じ task_id の説明を取り違えない。
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","session_id":"other","description":"Unrelated task"}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"task-a","session_id":"s1","status":"completed","summary":"Task done: all checks passed","summary_is_report":true}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    let done = out.lines().find(|line| line.contains('\u{2705}')).unwrap();
    assert!(done.contains("Task done: all checks passed"), "{done}");
    assert!(!done.contains("Unrelated task"), "{done}");
}

#[test]
fn a_failed_report_notification_keeps_the_report_as_the_reason() {
    // 失敗した報告の本文は理由を含み得るので、説明を見出しにして本文の先頭も添える。
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"Fetch the release notes"}"#,
        r#"{"type":"system","subtype":"task_notification","task_id":"task-a","status":"failed","summary":"Could not reach the archive.\nTried twice.","summary_is_report":true}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(
        out.contains(
            "Task failed (Fetch the release notes): Could not reach the archive. Tried twice."
        ),
        "{out}"
    );
}

#[test]
fn task_updated_without_a_start_falls_back_to_the_task_id() {
    let out = render(
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"killed","error":"API error"}}"#,
    );
    assert!(
        out.contains("Task killed (task:task-a): API error"),
        "{out}"
    );
}

#[test]
fn task_description_is_normalized_and_bounded() {
    let input = [
        serde_json::json!({"type":"system", "subtype":"task_started", "task_id":"task-a", "description":"検査\n".repeat(100)}),
        serde_json::json!({"type":"system", "subtype":"task_updated", "task_id":"task-a", "patch":{"status":"completed"}}),
    ].iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    let updated = out
        .lines()
        .find(|line| line.contains("Task completed"))
        .unwrap();
    assert!(updated.contains("検査 検査"), "{updated}");
    assert!(updated.ends_with("...)"), "{updated}");
    assert!(updated.chars().count() < 90, "{updated}");
}

#[test]
fn task_tracking_ignores_missing_or_invalid_identifiers() {
    for id in [
        serde_json::Value::Null,
        serde_json::json!(""),
        serde_json::json!(" \n "),
        serde_json::json!(42),
    ] {
        let input = [
            serde_json::json!({"type":"system", "subtype":"task_started", "task_id":id, "description":"Unrelated task"}),
            serde_json::json!({"type":"system", "subtype":"task_updated", "task_id":id, "patch":{"status":"completed"}}),
        ].iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
        let out = super::strip_ansi(&super::run_process(&input));
        let updated = out
            .lines()
            .find(|line| line.contains("Task completed"))
            .unwrap();
        assert_eq!(updated.trim(), "✅ Task completed");
    }
}

#[test]
fn task_progress_does_not_replace_the_start_description() {
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"Original task"}"#,
        r#"{"type":"system","subtype":"task_progress","task_id":"task-a","description":"Changing progress"}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"completed"}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(out.contains("Task completed (Original task)"), "{out}");
    assert!(!out.contains("Task completed (Changing progress)"), "{out}");
}

#[test]
fn task_start_replaces_the_description_when_an_id_is_reused() {
    let input = [
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"Old task"}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"completed"}}"#,
        r#"{"type":"system","subtype":"task_started","task_id":"task-a","description":"New task"}"#,
        r#"{"type":"system","subtype":"task_updated","task_id":"task-a","patch":{"status":"completed"}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    assert!(out.contains("Task completed (Old task)"), "{out}");
    assert!(out.contains("Task completed (New task)"), "{out}");
}

#[test]
fn task_descriptions_are_isolated_between_sessions() {
    let input = [
        r#"{"type":"system","subtype":"task_started","session_id":"session-a","task_id":"task-a","description":"First session"}"#,
        r#"{"type":"system","subtype":"task_updated","session_id":"session-b","task_id":"task-a","patch":{"status":"completed"}}"#,
        r#"{"type":"system","subtype":"task_started","session_id":"session-b","task_id":"task-a","description":"Second session"}"#,
        r#"{"type":"system","subtype":"task_updated","session_id":"session-a","task_id":"task-a","patch":{"status":"completed"}}"#,
        r#"{"type":"system","subtype":"task_updated","session_id":"session-b","task_id":"task-a","patch":{"status":"completed"}}"#,
    ].join("\n");
    let out = super::strip_ansi(&super::run_process(&input));
    let updates = out
        .lines()
        .filter(|line| line.contains("Task completed"))
        .collect::<Vec<_>>();
    assert!(updates[0].ends_with("(task:task-a)"), "{out}");
    assert!(updates[1].ends_with("(First session)"), "{out}");
    assert!(updates[2].ends_with("(Second session)"), "{out}");
}

/// プラグインの UI ログは、対話実行なら画面に出る内容。`-p` ではこのイベントにしか残らない。
#[test]
fn ui_log_shows_the_plugin_and_text() {
    let out = render(
        r#"{"type":"system","subtype":"ui_log","plugin":"example-plugin","text":"its session.append hook was skipped. \"other-plugin\" runs first and sent the event on past it.","uuid":"u1","session_id":"s1"}"#,
    );
    assert_eq!(
        out,
        "\x1b[2m  \u{2139} example-plugin: its session.append hook was skipped. \"other-plugin\" runs first and sent the event on past it.\x1b[0m\n"
    );
}

/// 複数行の本文は 1 行に畳み、長い本文とプラグイン名は切り詰める。
#[test]
fn ui_log_is_collapsed_and_bounded() {
    let long_text = "x".repeat(300);
    let long_plugin = "p".repeat(80);
    let out = render(&format!(
        r#"{{"type":"system","subtype":"ui_log","plugin":"{long_plugin}","text":"first\nsecond {long_text}"}}"#
    ));
    assert_eq!(out.lines().count(), 1, "{out:?}");
    assert!(out.contains("first second"), "{out:?}");
    assert!(out.contains(&format!("{}...:", "p".repeat(37))), "{out:?}");
    assert!(!out.contains(&"x".repeat(200)), "{out:?}");
}

/// プラグイン名が無ければ `UI log` とし、本文が空・欠落・型違いなら何も出さない。
#[test]
fn ui_log_without_plugin_or_text() {
    assert!(
        render(r#"{"type":"system","subtype":"ui_log","text":"hello"}"#)
            .contains("\u{2139} UI log: hello")
    );
    assert_eq!(
        render(r#"{"type":"system","subtype":"ui_log","plugin":"p","text":" \n "}"#),
        ""
    );
    assert_eq!(
        render(r#"{"type":"system","subtype":"ui_log","plugin":"p"}"#),
        ""
    );
    assert_eq!(
        render(r#"{"type":"system","subtype":"ui_log","plugin":"p","text":42}"#),
        ""
    );
}

/// 拒否されて別モデルでも再試行しなかった場合。ターンはここで終わるので、モデルとカテゴリを
/// 残す。拒否された内容と説明は出さない。
#[test]
fn model_refusal_without_fallback_shows_the_model_and_category() {
    let out = render(
        r#"{"type":"system","subtype":"model_refusal_no_fallback","original_model":"claude-opus-5-5[1m]","request_id":"req_1","api_refusal_category":"cyber","api_refusal_explanation":"long policy text","content":"refused body"}"#,
    );
    assert_eq!(
        out,
        "\x1b[33m  \u{26a0} Model refused without a fallback: claude-opus-5-5 (category:cyber)\x1b[0m\n"
    );
    // モデル名もカテゴリも無くても、拒否で終わった事実は残す。
    assert_eq!(
        render(
            r#"{"type":"system","subtype":"model_refusal_no_fallback","api_refusal_category":null}"#
        ),
        "\x1b[33m  \u{26a0} Model refused without a fallback: ?\x1b[0m\n"
    );
}

/// 最後の result の後に届き、終了コードは 0 のままになる。会話の記録が欠けたときだけ、
/// 再開への影響を書く。
#[test]
fn session_writes_lost_tells_what_was_lost_and_the_effect_on_resuming() {
    let out = render(
        r#"{"type":"system","subtype":"session_writes_lost","error_code":"ENOSPC","lost":["transcript","global_config"],"transcript_session_ids":["s1"]}"#,
    );
    assert_eq!(
        out,
        "\x1b[31m  \u{26a0} Session writes lost (ENOSPC): transcript, global_config \u{2014} resuming this session may miss part of the conversation\x1b[0m\n"
    );
    let config_only = render(
        r#"{"type":"system","subtype":"session_writes_lost","error_code":"EDQUOT","lost":["global_config"]}"#,
    );
    assert_eq!(
        config_only,
        "\x1b[31m  \u{26a0} Session writes lost (EDQUOT): global_config\x1b[0m\n"
    );
    // 詳細が読めなくても、失われた事実は残す。
    assert_eq!(
        render(r#"{"type":"system","subtype":"session_writes_lost","lost":[7,""]}"#),
        "\x1b[31m  \u{26a0} Session writes lost\x1b[0m\n"
    );
}

/// 圧縮の失敗だけを出す。開始（`compacting`）・成功・リクエスト中の通知は出さない。
#[test]
fn status_reports_only_a_failed_compaction() {
    let failed = render(
        r#"{"type":"system","subtype":"status","status":null,"compact_result":"failed","compact_error":"prompt is\ntoo long"}"#,
    );
    assert_eq!(
        failed,
        "\x1b[33m  \u{26a0} Context compaction failed: prompt is too long\x1b[0m\n"
    );
    assert_eq!(
        render(r#"{"type":"system","subtype":"status","status":null,"compact_result":"failed"}"#),
        "\x1b[33m  \u{26a0} Context compaction failed\x1b[0m\n"
    );
    for silent in [
        r#"{"type":"system","subtype":"status","status":"requesting"}"#,
        r#"{"type":"system","subtype":"status","status":"compacting"}"#,
        r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#,
    ] {
        assert_eq!(render(silent), "", "{silent}");
    }
}

/// 使用量の上限を CLI 自身が待つ間は何も届かない。何をいつまで待つのかを残す。
#[test]
fn api_retry_explains_a_long_wait() {
    let now = chrono::Local::now().timestamp();
    let waiting = render(
        &serde_json::json!({
            "type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10,
            "retry_delay_ms": 7_500_000, "error_status": 429, "error": "rate_limit",
            "usage_limit": {"rate_limit_type": "five_hour", "resets_at": now + 7_500}
        })
        .to_string(),
    );
    assert!(
        waiting.contains(
            "API retry 1/10: rate_limit (429) \u{2014} waiting for the five_hour limit (resets "
        ),
        "{waiting:?}"
    );
    assert!(
        waiting.contains("), next attempt in 2h 5m 0s\x1b[0m"),
        "{waiting:?}"
    );

    // 上限の種類が分からなくても、上限を待っていることは書く。
    let unnamed = render(
        r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"error_status":429,"error":"rate_limit","usage_limit":{}}"#,
    );
    assert!(
        unnamed.ends_with("(429) \u{2014} waiting for the usage limit\x1b[0m\n"),
        "{unnamed:?}"
    );

    // 応答が返らなかったときは、エラー名が無くても待った時間を書く。
    let silent = render(
        r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":1,"retry_delay_ms":500,"error_status":null,"error":"unknown","no_response":{"waited_ms":90000,"retry_wait_ms":180000}}"#,
    );
    assert_eq!(
        silent,
        "\x1b[33m  \u{26a0} API retry 1/1 \u{2014} no response for 1m 30s\x1b[0m\n"
    );
}

/// 数秒の待ちはどのリトライにも付くので書かない。10 秒以上の待ちだけを書く。
#[test]
fn api_retry_shows_the_delay_only_from_ten_seconds() {
    let retry = |delay_ms: u64| {
        render(&format!(
            r#"{{"type":"system","subtype":"api_retry","attempt":3,"max_retries":10,"retry_delay_ms":{delay_ms},"error_status":529,"error":"overloaded"}}"#
        ))
    };
    assert_eq!(
        retry(9_999),
        "\x1b[33m  \u{26a0} API retry 3/10: overloaded (529)\x1b[0m\n"
    );
    assert_eq!(
        retry(10_000),
        "\x1b[33m  \u{26a0} API retry 3/10: overloaded (529) \u{2014} next attempt in 10s\x1b[0m\n"
    );
}

/// 実行が止まる案内と警告は、通常の案内に紛れないよう警告として出す。
#[test]
fn informational_warnings_and_stops_stand_out() {
    let stops = render(
        r#"{"type":"system","subtype":"informational","level":"info","content":"Stop hook denied continuation","prevent_continuation":true}"#,
    );
    assert_eq!(
        stops,
        "\x1b[33m  \u{26a0} Notice (execution stops): Stop hook denied continuation\x1b[0m\n"
    );
    let warning = render(
        r#"{"type":"system","subtype":"informational","level":"warning","content":"context is almost full"}"#,
    );
    assert_eq!(
        warning,
        "\x1b[33m  \u{26a0} Notice: context is almost full\x1b[0m\n"
    );
    let notice = render(
        r#"{"type":"system","subtype":"informational","level":"notice","content":"plain","prevent_continuation":false}"#,
    );
    assert_eq!(notice, "\x1b[2m  \u{2139} Notice: plain\x1b[0m\n");
    assert_eq!(
        render(
            r#"{"type":"system","subtype":"informational","content":" ","prevent_continuation":true}"#
        ),
        ""
    );
}

/// 再開したプロセスが前のプロセスの未完了タスクを閉じた通知には、その理由を添える。
#[test]
fn task_notification_tells_why_a_resumed_process_closed_the_task() {
    let out = render(
        r#"{"type":"system","subtype":"task_notification","task_id":"t1","status":"stopped","reason":"unfinished_at_resume","task_type":"local_agent","summary":"Review the parser"}"#,
    );
    assert_eq!(
        out,
        "\x1b[33m  \u{23f9} Task stopped: Review the parser (unfinished_at_resume)\x1b[0m\n"
    );
}

/// 成功したフックの案内（`systemMessage`）は、生の JSON ではなく本文を出す。
#[test]
fn hook_system_message_is_shown_as_text() {
    let out = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","hook_event":"SessionStart","output":"{\"systemMessage\": \"Removed 22 unused tools\\nfrom this session\", \"suppressOutput\": true}\n","stdout":"","stderr":"","exit_code":0,"outcome":"success"}"#,
    );
    assert_eq!(
        out,
        "\x1b[2m  \u{2139} Hook SessionStart:startup: Removed 22 unused tools from this session\x1b[0m\n"
    );
}

/// 実行を止める指示・失敗・本文の無い案内は、案内として畳まずに従来どおり出力を見せる。
#[test]
fn hook_system_message_does_not_hide_a_stop_or_a_failure() {
    for output in [
        r#"{\"continue\":false,\"systemMessage\":\"stop here\"}"#,
        r#"{\"decision\":\"block\",\"systemMessage\":\"stop here\"}"#,
        r#"{\"systemMessage\":\" \"}"#,
    ] {
        let out = render(&format!(
            r#"{{"type":"system","subtype":"hook_response","hook_name":"Stop","output":"{output}","stdout":"","stderr":"","exit_code":0,"outcome":"success"}}"#
        ));
        assert!(
            out.contains("\u{26a0} Hook Stop (outcome:success"),
            "{out:?}"
        );
        assert!(out.contains("systemMessage"), "{out:?}");
    }
    let failed = render(
        r#"{"type":"system","subtype":"hook_response","hook_name":"Stop","output":"{\"systemMessage\":\"x\"}","stdout":"","stderr":"","exit_code":1,"outcome":"error"}"#,
    );
    assert!(failed.contains("outcome:error"), "{failed:?}");
}
