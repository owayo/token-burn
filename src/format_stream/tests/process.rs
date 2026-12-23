//! `process` のストリーム処理フロー全般（テキスト/思考/ツール使用/通知/フック等）のテスト。

use super::*;

#[test]
fn informational_notice_is_shown_separately_from_text() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Before"}}}"#,
        r#"{"type":"system","subtype":"informational","level":"notice","content":"PostToolUse: Check the repeated\n\u001b[2Jfailure."}"#,
        r#"{"type":"system","subtype":"informational","level":"notice","content":" \n "}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"After"}}}"#,
    ]
    .join("\n");
    let output = run_process(&input);
    assert!(!output.contains("\x1b[2J"));
    let clean = strip_ansi(&output);
    assert_eq!(
        clean.lines().collect::<Vec<_>>(),
        [
            "Before",
            "  ℹ Notice: PostToolUse: Check the repeated failure.",
            "After"
        ]
    );
}

#[test]
fn external_tool_names_and_task_states_stay_on_single_lines() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tool_1","name":"Tool\nName\u001b[2J"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        r#"{"type":"tool_progress","tool_name":"Tool\nName\u001b[2J","elapsed_time_seconds":5}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool_1"}]}}"#,
        r#"{"type":"system","subtype":"task_progress","description":"Example task","last_tool_name":"Tool\nName\u001b[2J"}"#,
        r#"{"type":"system","subtype":"task_updated","patch":{"status":"waiting\nfor\u001b[2J output"}}"#,
    ]
    .join("\n");
    let output = run_process(&input);
    assert!(!output.contains("\x1b[2J"));
    let clean = strip_ansi(&output);
    assert_eq!(
        clean.lines().collect::<Vec<_>>(),
        [
            "🔧 Tool Name",
            "  ⏱ Tool Name running (5s)",
            "  ✓ Tool Name",
            "  🔄 Example task (Tool Name)",
            "  ℹ Task waiting for output",
        ]
    );
}

#[test]
fn permission_denied_does_not_join_an_open_thinking_line() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"調査中"}}}"#,
        r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","decision_reason":"Permission prompts are not available in this context"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"続行"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ].join("\n");
    let clean = strip_ansi(&run_process(&input));
    let denial = clean
        .lines()
        .find(|line| line.contains("Permission denied"))
        .expect("権限拒否を表示する");
    assert!(!denial.contains('💭'), "{clean}");
    assert!(
        clean.lines().filter(|line| line.contains('💭')).count() >= 2,
        "{clean}"
    );
}

#[test]
fn process_text_only_response() {
    // 思考ブロックなしの単純なテキスト応答（例: "say hello"）
    let input = [
            r#"{"type":"system","subtype":"init","cwd":"/tmp","session_id":"s1"}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-opus-4-6","id":"msg_1"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" world!"}}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Hello world!"}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"}}}"#,
            r#"{"type":"stream_event","event":{"type":"message_stop"}}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#,
            r#"{"type":"result","subtype":"success","total_cost_usd":0.2148,"duration_ms":5191,"usage":{"input_tokens":3,"cache_read_input_tokens":14726,"output_tokens":45}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("Hello world!"));
    assert!(clean.contains("$0.2148"));
    assert!(clean.contains("0m 5s"));
    assert!(clean.contains("in:14,729 out:45"));
    // system/assistant/rate_limit は表示しない
    assert!(!clean.contains("init"));
    assert!(!clean.contains("rate_limit"));
}

#[test]
fn process_thinking_then_tool_use() {
    // 思考ブロック → ツール使用 → ツール結果 → テキスト応答
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Let me analyze this code..."}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"/src/main.rs\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"fn main() {}"}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Found the file."}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    // 思考インジケーター
    assert!(clean.contains("\u{1f4ad}"));
    // ツール名とファイルパス
    assert!(clean.contains("\u{1f527} Read"));
    assert!(clean.contains("/src/main.rs"));
    // ツール結果にツール名が表示される
    assert!(
        clean.contains("\u{2713} Read"),
        "expected '✓ Read' in: {}",
        clean
    );
    // テキスト応答
    assert!(clean.contains("Found the file."));
}

#[test]
fn process_non_json_passthrough() {
    let input = "plain text line\nanother line\n";
    let output = run_process(input);
    assert!(output.contains("plain text line"));
    assert!(output.contains("another line"));
}

/// JSON として読めてもイベント（`type` を持つオブジェクト）でない行は、JSON 以外の行と同じく
/// そのまま出す。イベントの分岐へ流していた頃は黙って捨てられ、ペインにも `.log` にも
/// 残らなかった（stderr に合流したラッパーやフックの出力）。
#[test]
fn json_lines_that_are_not_events_are_passed_through() {
    let input = "12345\n\"quoted\"\n[1,2]\nnull\n{\"level\":\"warn\",\"msg\":\"hook output\"}\n{\"type\":7}\n";
    assert_eq!(run_process(input), input);
}

#[test]
fn process_tool_progress_shows_elapsed_time() {
    let input = [
        r#"{"type":"tool_progress","tool_name":"Bash","tool_use_id":"tool_1","elapsed_time_seconds":30,"heartbeat":true}"#,
        r#"{"type":"tool_progress","tool_name":"Bash","tool_use_id":"tool_1","elapsed_time_seconds":570,"heartbeat":true}"#,
        r#"{"type":"tool_progress","tool_name":"Bash","tool_use_id":"tool_1","elapsed_time_seconds":3600,"heartbeat":true}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert!(clean.contains("Bash running (30s)"));
    assert!(clean.contains("Bash running (9m 30s)"));
    assert!(clean.contains("Bash running (1h 0m 0s)"));
}

/// 並列に動くと同じ `Bash running` が何本も並ぶので、ツールに付けられた説明を添える。
#[test]
fn process_tool_progress_shows_the_tool_description() {
    let input = r#"{"type":"tool_progress","tool_name":"Bash","tool_use_id":"tool_1-heartbeat-0","elapsed_time_seconds":60,"heartbeat":true,"description":"Run the full Rust\ntest suite"}"#;
    assert_eq!(
        run_process(input),
        "\x1b[2m  \u{23f1} Bash running (1m 0s) \u{2014} Run the full Rust test suite\x1b[0m\n"
    );
}

/// サブエージェントの API リトライは、どのタスクが待たされているのかと共に警告として出す。
#[test]
fn process_tool_progress_shows_a_subagent_api_retry() {
    let input = r#"{"type":"tool_progress","tool_name":"Agent","tool_use_id":"tool_1","elapsed_time_seconds":120,"description":"Review the parser","subagent_retry":{"agent_id":"a1","attempt":3,"max_retries":10,"retry_delay_ms":4000,"error_status":529,"error_category":"overloaded"}}"#;
    assert_eq!(
        run_process(input),
        "\x1b[33m  \u{23f1} Agent running (2m 0s, API retry 3/10: overloaded 529) \u{2014} Review the parser\x1b[0m\n"
    );
    // HTTP 応答の無い失敗（`error_status: null`）と、項目の欠けた通知。
    let without_status = r#"{"type":"tool_progress","tool_name":"Agent","elapsed_time_seconds":5,"subagent_retry":{"attempt":1,"error_status":null,"error_category":"network"}}"#;
    assert!(
        run_process(without_status).contains("Agent running (5s, API retry 1: network)"),
        "{}",
        run_process(without_status)
    );
}

#[test]
fn process_tool_progress_ignores_incomplete_events() {
    let input = [
        r#"{"type":"tool_progress","tool_use_id":"tool_1","elapsed_time_seconds":30}"#,
        r#"{"type":"tool_progress","tool_name":"Bash","tool_use_id":"tool_1"}"#,
    ]
    .join("\n");
    assert!(run_process(&input).is_empty());
}

#[test]
fn process_text_then_tool_use_inserts_newline() {
    // テキストブロックが改行なしで終わった直後にツール使用が来ても、
    // 同じ行に "...します。🔧 WebFetch" のように連結されないこと。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"公式ドキュメントを並列で取得します。"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t_wf","name":"WebFetch","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"url\":\"https://example.com\",\"prompt\":\"summarize\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        !clean.contains("します。\u{1f527} WebFetch"),
        "text and tool emoji must not be on the same line: {}",
        clean
    );
    assert!(
        clean.contains("します。\n"),
        "expected newline after text block: {}",
        clean
    );
    assert!(clean.contains("\u{1f527} WebFetch"));
}

#[test]
fn process_text_already_ending_with_newline_no_double_newline() {
    // テキスト自体が改行で終わっている場合は改行を二重に出さない。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"line1\n"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"/x.rs\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("line1\n\n\u{1f527}"),
        "double newline detected: {clean:?}"
    );
    assert!(clean.contains("line1\n\u{1f527} Read"));
}

#[test]
fn process_bash_tool_with_description() {
    // 実際の Bash ツールと同じ入力形式
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t_bash","name":"Bash","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"pnpm install\",\"description\":\"Install dependencies\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t_bash","type":"tool_result","content":"+ typescript 5.9.3"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{1f527} Bash"),
        "expected Bash tool icon in: {}",
        clean
    );
    assert!(
        clean.contains("pnpm install"),
        "expected command in: {}",
        clean
    );
    assert!(
        clean.contains("(Install dependencies)"),
        "expected description in: {}",
        clean
    );
}

#[test]
fn process_malformed_tool_input_shows_unparsed() {
    // 実データで観測したケース: モデルが不正な JSON をツール入力として出力すると、
    // ストリーミングで蓄積した partial_json がパースできない（"offset": 1, 110 の
    // ように余分な値が混入）。従来は「🔧 Read」だけの詳細空行だったが、修正後は
    // unparsed:<n> chars として malformed を可視化する。直後の tool_result エラー
    // サマリーも併記される。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t_bad","name":"Read","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\": \"/tmp/a.ts\", \"offset\": 1, 110, \"limit\": 40}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t_bad","type":"tool_result","is_error":true,"content":"<tool_use_error>InputValidationError: Read was called with input that could not be parsed as JSON.</tool_use_error>"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{1f527} Read unparsed:"),
        "malformed 入力は unparsed として可視化されるべき: {}",
        clean
    );
    assert!(
        clean.contains("\u{2717} Read"),
        "tool_result のエラーが併記されるべき: {}",
        clean
    );
}

#[test]
fn process_multi_turn_read_edit_bash() {
    // Read → Edit → Bash の複数ツール連続実行
    let input = [
            // 1ターン目: Read
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"/src/index.ts\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"export function add(a, b) { return a + b; }"}]}}"#,
            // 2ターン目: Edit
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t2","name":"Edit","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"/src/index.test.ts\",\"old_string\":\"test1\",\"new_string\":\"test1\\ntest2\\ntest3\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t2","type":"tool_result","content":"Updated successfully."}]}}"#,
            // 3ターン目: Bash
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t3","name":"Bash","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"pnpm exec tsc --noEmit\",\"description\":\"Type check\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t3","type":"tool_result","content":""}]}}"#,
            // 最終テキスト
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            // 結果
            r#"{"type":"result","total_cost_usd":0.55,"duration_ms":41000,"num_turns":4,"usage":{"input_tokens":10,"cache_read_input_tokens":1000,"output_tokens":100}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    // Read ツール
    assert!(clean.contains("\u{1f527} Read"));
    assert!(clean.contains("/src/index.ts"));
    assert!(clean.contains("\u{2713} Read"));
    // Edit ツール
    assert!(clean.contains("\u{1f527} Edit"));
    assert!(clean.contains("/src/index.test.ts"));
    assert!(clean.contains("(+2/-0)"));
    assert!(clean.contains("\u{2713} Edit"));
    // Bash ツール
    assert!(clean.contains("\u{1f527} Bash"));
    assert!(clean.contains("pnpm exec tsc --noEmit"));
    assert!(clean.contains("(Type check)"));
    assert!(clean.contains("\u{2713} Bash"));
    // テキスト
    assert!(clean.contains("Done."));
    // 結果
    assert!(clean.contains("(4 turns)"));
}

#[test]
fn process_system_task_started_shows_description() {
    // 実データに出る task_started は開始通知として表示する
    let input = [
            r#"{"type":"system","subtype":"init","cwd":"/tmp","session_id":"s1"}"#,
            r#"{"type":"system","subtype":"task_started","task_type":"in_process_teammate","task_id":"abc-123","tool_use_id":"tu_1","description":"implement feature"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("implement feature"));
    assert!(clean.contains("in_process_teammate"));
    // テキストは表示される
    assert!(clean.contains("Hello"));
}

#[test]
fn process_system_task_started_prefers_concrete_subagent_type() {
    // 実データでは local_agent と具体的な subagent_type が併記される。
    let input = r#"{"type":"system","subtype":"task_started","task_type":"local_agent","subagent_type":"general-purpose","task_id":"abc-123","tool_use_id":"tu_1","description":"Review the implementation"}"#;

    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("Review the implementation (general-purpose)"));
    assert!(!clean.contains("(local_agent)"));
}

#[test]
fn process_team_create_then_task_spawn() {
    // TeamCreate → Task の順でチームエージェントを起動する流れ
    let input = [
            // チームを作成
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tc1","name":"TeamCreate","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"team_name\":\"demo-team\",\"description\":\"Build demo project\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"tc1","type":"tool_result","content":"Team created"}]}}"#,
            // Task 起動
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"ts1","name":"Task","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"description\":\"implement utils\",\"name\":\"worker-1\",\"subagent_type\":\"general-purpose\",\"team_name\":\"demo-team\",\"prompt\":\"Create utility module\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"ts1","type":"tool_result","content":"{\"status\":\"teammate_spawned\"}"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    // チーム作成ツール
    assert!(
        clean.contains("\u{1f527} TeamCreate"),
        "expected TeamCreate tool in: {}",
        clean
    );
    assert!(
        clean.contains("demo-team"),
        "expected team name in: {}",
        clean
    );
    assert!(
        clean.contains("\u{2713} TeamCreate"),
        "expected checkmark for TeamCreate in: {}",
        clean
    );
    // Task ツール
    assert!(
        clean.contains("\u{1f527} Task"),
        "expected Task tool in: {}",
        clean
    );
    assert!(
        clean.contains("worker-1 — implement utils (general-purpose)"),
        "エージェント名・説明・種別が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("\u{2713} Task"),
        "expected checkmark for Task in: {}",
        clean
    );
}

#[test]
fn process_subagent_tool_uses_from_assistant_message() {
    // サブエージェントの tool_use は stream_event ではなく assistant message として届く。
    // assistant message 内の tool_use に parent_tool_use_id が入り、
    // 後続の user message の tool_result がその ID を参照する。
    let input = [
            r#"{"type":"system","subtype":"init"}"#,
            // tool_use を 2 つ含む assistant message
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"sub_read_1","name":"Read","input":{"file_path":"/src/lib.rs"},"parent_tool_use_id":"task_1"},{"type":"tool_use","id":"sub_glob_2","name":"Glob","input":{"pattern":"**/*.rs"},"parent_tool_use_id":"task_1"}]}}"#,
            // 2 つの tool_result を返す user message
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"sub_read_1","content":"file contents"},{"type":"tool_result","tool_use_id":"sub_glob_2","content":"src/lib.rs\nsrc/main.rs"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    // どちらの結果も "?" ではなく正しいツール名を表示する
    assert!(
        clean.contains("\u{2713} Read"),
        "expected '✓ Read' but got: {}",
        clean
    );
    assert!(
        clean.contains("\u{2713} Glob"),
        "expected '✓ Glob' but got: {}",
        clean
    );
    assert!(
        !clean.contains("\u{2713} ?"),
        "should not contain '✓ ?' fallback: {}",
        clean
    );
}

#[test]
fn process_assistant_fallback_and_cache_miss_notices_are_deduplicated() {
    // 実 jsonl ではモデル切替は assistant.content の fallback にだけ現れる。
    // diagnostics は partial message ごとに同じ内容が繰り返されるため 1 回だけ表示する。
    let fallback = r#"{"type":"assistant","message":{"id":"msg-fallback","content":[{"type":"fallback","from":{"model":"claude-fable-5"},"to":{"model":"claude-opus-4-8[1m]"}}],"diagnostics":null}}"#;
    let diagnostic = r#"{"type":"assistant","message":{"id":"msg-cache","content":[],"diagnostics":{"cache_miss_reason":{"type":"model_changed","cache_missed_input_tokens":152448}}}}"#;
    let input = [fallback, diagnostic, diagnostic].join("\n");

    let clean = strip_ansi(&run_process(&input));

    assert!(clean.contains("Model fallback: claude-fable-5 \u{2192} claude-opus-4-8"));
    assert!(!clean.contains("[1m]"), "{clean}");
    assert!(clean.contains("Cache miss: model_changed (152,448 input tokens)"));
    assert_eq!(clean.matches("Cache miss:").count(), 1);
}

#[test]
fn process_cache_miss_notice_breaks_open_thinking_line() {
    // ensure_thinking_started は "\x1b[2m💭 " を改行なしで書く。
    // --include-partial-messages では思考の途中で assistant イベントが届くため、
    // 通知をそのまま書くと 💭 の行に連結され、通知末尾の \x1b[0m が思考ブロックの
    // dim を打ち消していた（実ログで確認）。通知は必ず独立した行から始める。
    let thinking_delta = format!(
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"thinking_delta","thinking":"{}"}}}}}}"#,
        "analyzing ".repeat(25)
    );
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        thinking_delta.as_str(),
        r#"{"type":"assistant","message":{"id":"msg-cache","content":[],"diagnostics":{"cache_miss_reason":{"type":"model_changed","cache_missed_input_tokens":152448}}}}"#,
        thinking_delta.as_str(),
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));

    assert!(clean.contains("Cache miss: model_changed"), "{clean:?}");
    // 💭 と通知が同じ行に載っていないこと
    assert!(
        !clean
            .lines()
            .any(|line| line.contains('\u{1f4ad}') && line.contains("Cache miss")),
        "通知が思考行に連結されている: {clean:?}"
    );
    // 通知は行頭（直前が改行）から始まる
    assert!(
        clean.contains("\n  \u{26a0} Cache miss:"),
        "通知が独立した行から始まっていない: {clean:?}"
    );
}

#[test]
fn process_notice_after_thinking_restores_dim_prefix() {
    // 行を閉じたら thinking_started をリセットし、次の thinking_delta で
    // 💭 プレフィックスから描き直す。リセットしないと通知以降の進捗ドットが
    // dim 無しの裸の "." として散らばる。
    let thinking_delta = format!(
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"thinking_delta","thinking":"{}"}}}}}}"#,
        "analyzing ".repeat(25)
    );
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        thinking_delta.as_str(),
        r#"{"type":"assistant","message":{"id":"msg-cache","content":[],"diagnostics":{"cache_miss_reason":{"type":"model_changed","cache_missed_input_tokens":152448}}}}"#,
        thinking_delta.as_str(),
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));

    assert_eq!(
        clean.matches('\u{1f4ad}').count(),
        2,
        "通知の前後で 💭 が 2 回描かれるはず: {clean:?}"
    );
}

#[test]
fn process_assistant_without_notice_keeps_thinking_line_open() {
    // assistant イベントは 1 セッションで数千件届くが大半は通知を伴わない。
    // 通知の有無に関わらず毎回行を閉じると、💭 の進捗ドットが 1 行ずつ分断される。
    // 通知をバッファして「出力がある場合だけ」閉じる実装であることを固定する。
    let thinking_delta = format!(
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"thinking_delta","thinking":"{}"}}}}}}"#,
        "analyzing ".repeat(25)
    );
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        thinking_delta.as_str(),
        r#"{"type":"assistant","message":{"id":"msg-plain","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/x.rs"}}],"diagnostics":null}}"#,
        thinking_delta.as_str(),
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));

    assert_eq!(
        clean.matches('\u{1f4ad}').count(),
        1,
        "通知の無い assistant で思考行を分断してはいけない: {clean:?}"
    );
}

#[test]
fn process_model_fallback_notice_breaks_open_text_line() {
    // テキストブロックが改行なしで途中まで出ている状態で通知が届いても、
    // 同じ行に連結しない。かつ finalize_block が改行を二重に足さない。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"公式ドキュメントを取得します。"}}}"#,
        r#"{"type":"assistant","message":{"id":"msg-fallback","content":[{"type":"fallback","from":{"model":"claude-fable-5"},"to":{"model":"claude-opus-4-8"}}],"diagnostics":null}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));

    assert!(
        clean.contains("します。\n  \u{21aa} Model fallback"),
        "通知がテキスト行に連結されている: {clean:?}"
    );
    assert!(
        !clean.contains("します。\n\n"),
        "改行が二重になっている: {clean:?}"
    );
}

#[test]
fn process_input_json_delta_before_block_start() {
    // 実装によっては delta が start より先に見えることがあるため、
    // index 単位で入力断片を保持して後続 start と結合する。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"cargo test\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"Bash","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("\u{1f527} Bash"), "got: {}", clean);
    assert!(clean.contains("cargo test"), "got: {}", clean);
    assert!(clean.contains("\u{2713} Bash"), "got: {}", clean);
}

#[test]
fn process_message_stop_flushes_open_tool_use() {
    // content_block_stop が欠けても message_stop で未完了 block を確定する。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"/tmp/demo.txt\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"message_stop"}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("\u{1f527} Read"), "got: {}", clean);
    assert!(clean.contains("/tmp/demo.txt"), "got: {}", clean);
}

#[test]
fn process_server_tool_use() {
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srv1","name":"WebFetch","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"url\":\"https://example.com\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"srv1","content":"ok"}]}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("\u{1f527} WebFetch"), "got: {}", clean);
    assert!(clean.contains("https://example.com"), "got: {}", clean);
    assert!(clean.contains("\u{2713} WebFetch"), "got: {}", clean);
}

#[test]
fn process_writes_raw_stream_log() {
    let dir = tempfile::tempdir().unwrap();
    let raw_path = dir.path().join("raw.jsonl");
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            "",
            "plain text line",
        ]
        .join("\n");

    let _ = run_process_with_raw_log(&input, Some(&raw_path));
    let raw = std::fs::read_to_string(&raw_path).unwrap();

    assert!(raw.contains("\"content_block_start\""), "got: {}", raw);
    assert!(raw.contains("\"text_delta\""), "got: {}", raw);
    assert!(raw.contains("plain text line"), "got: {}", raw);
    assert!(raw.lines().count() >= 4, "got: {}", raw);
}

// --- truncate_str の単体テスト ---

#[test]
fn truncate_str_short_string_unchanged() {
    assert_eq!(truncate_str("hello", 10), "hello");
}

#[test]
fn truncate_str_exact_length_unchanged() {
    assert_eq!(truncate_str("abcde", 5), "abcde");
}

#[test]
fn truncate_str_long_string_truncated() {
    assert_eq!(truncate_str("abcdefghij", 7), "abcd...");
}

#[test]
fn truncate_str_multibyte_counts_chars() {
    // 日本語 5 文字は 15 バイトでも、文字数としては 5 として扱う
    let s = "あいうえお";
    assert_eq!(truncate_str(s, 5), "あいうえお");
    assert_eq!(truncate_str(s, 4), "あ...");
}

#[test]
fn truncate_str_folds_newlines_into_spaces() {
    // 呼び出し元はすべて 1 行の中へ埋め込む用途。改行が残ると 1 イベント 1 行の
    // 不変条件が破れ、`\x1b[2m` を開いたまま改行して閉じる `\x1b[0m` が最終行に
    // しか出ない（実ログの Bash ツール行 145 件がこれで割れていた）。
    assert_eq!(truncate_str("a\nb", 10), "a b");
    // CRLF は 1 つの改行なので空白 1 つ（CR は制御文字の除去で LF にそろえる）。
    assert_eq!(truncate_str("a\r\nb", 10), "a b");
    assert_eq!(truncate_str("a\rb", 10), "a b");
    // 改行も 1 文字として数えるので、切り詰め幅の契約は変わらない。
    assert_eq!(truncate_str("ab\ncdefgh", 7), "ab c...");
}

#[test]
fn process_bash_tool_line_stays_on_one_line() {
    // 実データの Bash コマンドはヒアドキュメントや複数行スクリプトで改行を含む
    // （2,797 件中 284 件が先頭 60 文字以内で改行）。ツール行は必ず 1 行に収める。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","name":"Bash","id":"t_nl","input":{}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"cat > f <<'EOF'\nimport re\nprint(1)\nEOF\", \"description\": \"multi\nline\"}"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let output = run_process(&input);
    let tool_lines: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("\u{1f527}"))
        .collect();

    assert_eq!(tool_lines.len(), 1, "ツール行は 1 行であるべき: {output:?}");
    assert!(
        tool_lines[0].ends_with("\x1b[0m"),
        "行末で装飾を閉じるべき: {:?}",
        tool_lines[0]
    );
    assert!(!strip_ansi(tool_lines[0]).contains('\n'));
}

#[test]
fn process_empty_tool_input_on_block_stop() {
    // tool_input が空（partial_json なし）で content_block_stop が来た場合
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"Read","id":"t1"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop"}}"#,
        ]
        .join("\n");
    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("Read"), "ツール名が表示されるべき");
}

#[test]
fn process_unknown_tool_result_id() {
    // tool_id_map に存在しない ID の tool_result
    let input = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"unknown-id","content":"ok"}]}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("?"), "不明なツールは '?' と表示されるべき");
}

#[test]
fn tool_result_from_subagent_shows_task_attribution() {
    // 実 jsonl 20260904_090738/0001_depup より。サブエージェント内で走ったツールの
    // 結果はメインループの出力と同じストリームへ混ざるため、どのタスクのものかを
    // 添えないと並列 22 タスクの `✓ Bash` を区別できない。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"Bash","id":"t_sub"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop"}}"#,
        r#"{"type":"user","subagent_type":"general-purpose","task_description":"registry/HTTP/OSVレビュー","message":{"content":[{"type":"tool_result","tool_use_id":"t_sub","is_error":false,"content":"ok"}]}}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert!(clean.contains("Bash @registry/HTTP/OSVレビュー"), "{clean}");
}

/// サブエージェントの成功した結果には `tool_use_result` が付かない。Bash の出力は
/// `message.content` から補い、出力が無いとき・Bash 以外・失敗のときは補わない。
#[test]
fn subagent_bash_result_shows_the_output_from_the_content() {
    let subagent_result = |tool: &str, content: &str, is_error: bool| {
        let input = [
            serde_json::json!({
                "type": "assistant", "parent_tool_use_id": "t_agent", "task_description": "review",
                "message": {"id": "m1", "content": [
                    {"type": "tool_use", "id": "t_sub", "name": tool, "input": {}}
                ]}
            })
            .to_string(),
            serde_json::json!({
                "type": "user", "parent_tool_use_id": "t_agent", "task_description": "review",
                "message": {"content": [
                    {"type": "tool_result", "tool_use_id": "t_sub", "is_error": is_error, "content": content}
                ]}
            })
            .to_string(),
        ]
        .join("\n");
        strip_ansi(&run_process(&input))
            .lines()
            .last()
            .unwrap_or_default()
            .to_string()
    };

    assert_eq!(
        subagent_result(
            "Bash",
            "running 3 tests\n\ntest result: \u{1b}[32mok\u{1b}[0m. 3 passed",
            false
        ),
        "  \u{2713} Bash @review [result:running 3 tests test result: ok. 3 passed]"
    );
    let long = subagent_result("Bash", &"x".repeat(500), false);
    assert!(
        long.ends_with(&format!("[result:{}...]", "x".repeat(67))),
        "{long}"
    );
    for silent in ["(Bash completed with no output)", "", " \n "] {
        assert_eq!(
            subagent_result("Bash", silent, false),
            "  \u{2713} Bash @review",
            "{silent:?}"
        );
    }
    assert_eq!(
        subagent_result("Read", "1\tfile body", false),
        "  \u{2713} Read @review"
    );
    assert_eq!(
        subagent_result("Bash", "Exit code 1", true),
        "  \u{2717} Bash @review \u{2014} Exit code 1"
    );
}

#[test]
fn tool_result_from_subagent_falls_back_to_agent_type() {
    // description を持たない形式では種別へ落とす。
    let input = r#"{"type":"user","subagent_type":"Explore","message":{"content":[{"type":"tool_result","tool_use_id":"unknown","content":"ok"}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("@Explore"), "{clean}");
}

#[test]
fn tool_result_from_main_loop_has_no_attribution() {
    // メインループの結果には task_description / subagent_type が無く、従来表示のまま。
    let input = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"unknown","content":"ok"}]},"tool_use_result":{"stdout":"done"}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(!clean.contains('@'), "{clean}");
    assert!(clean.contains("stdout:done"), "{clean}");
}

#[test]
fn tool_result_error_from_subagent_keeps_summary_and_attribution() {
    // エラー行でも帰属をツール名の直後に置き、エラーサマリーと両立させる。
    let input = r#"{"type":"user","subagent_type":"general-purpose","task_description":"PHP 版比較のバグ修正","message":{"content":[{"type":"tool_result","tool_use_id":"unknown","is_error":true,"content":"File does not exist."}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("@PHP 版比較のバグ修正"), "{clean}");
    assert!(clean.contains("File does not exist."), "{clean}");
}

#[test]
fn tool_result_attribution_ignores_blank_task_description() {
    // 空白だけの description は帰属として無意味なので種別へ落とす。
    let input = r#"{"type":"user","subagent_type":"codex","task_description":"   ","message":{"content":[{"type":"tool_result","tool_use_id":"unknown","content":"ok"}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("@codex"), "{clean}");
}

#[test]
fn truncate_str_empty_string() {
    assert_eq!(truncate_str("", 10), "");
}

#[test]
fn truncate_str_max_three() {
    // max=3 では "..." を付けると 4 文字になり契約違反のため、
    // 単純に先頭 3 文字までで切り詰める。
    assert_eq!(truncate_str("abc", 3), "abc");
    assert_eq!(truncate_str("abcd", 3), "abc");
}

#[test]
fn truncate_str_max_zero() {
    // max=0: "..." の余地が無いため、いかなる入力に対しても空文字を返す。
    assert_eq!(truncate_str("", 0), "");
    assert_eq!(truncate_str("a", 0), "");
    assert_eq!(truncate_str("abc", 0), "");
}

#[test]
fn truncate_str_max_one_and_two_boundary() {
    // max <= 3 では "..." を付けない。文字数で単純切り詰めし、char 数が max 以下になることを保証する。
    assert_eq!(truncate_str("a", 1), "a"); // ちょうど 1 文字
    assert_eq!(truncate_str("ab", 1), "a"); // 1 文字超過 → 先頭 1 文字
    assert_eq!(truncate_str("ab", 2), "ab"); // ちょうど 2 文字
    assert_eq!(truncate_str("abc", 2), "ab"); // 2 文字超過 → 先頭 2 文字
}

#[test]
fn truncate_str_multibyte_at_truncation_boundary() {
    // マルチバイト文字でも切り詰めは「文字数」基準。max=4 で 5 文字なら 1 文字 + "..."
    assert_eq!(truncate_str("あいうえお", 4), "あ...");
    // max=3 ちょうどで 3 文字なら変化なし、4 文字でも単純に先頭 3 文字へ切り詰め。
    assert_eq!(truncate_str("あいう", 3), "あいう");
    assert_eq!(truncate_str("あいうえ", 3), "あいう");
}

#[test]
fn truncate_str_one_char_over_max_keeps_max_minus_three() {
    // max=10 で 11 文字 → 先頭 7 文字 + "..."
    assert_eq!(truncate_str("abcdefghijk", 10), "abcdefg...");
}

#[test]
fn process_task_progress_shows_subagent_progress() {
    let input = [
            r#"{"type":"system","subtype":"task_progress","task_id":"abc","tool_use_id":"tu1","description":"Running List all files","usage":{"total_tokens":5000,"tool_uses":1,"duration_ms":4823},"last_tool_name":"Bash"}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    // 累積トークンは実データ 1,254 件すべてに入り、10 万トークン級が常態。
    // どのサブエージェントが枠を食っているかを実行中に読み取る唯一の手掛かり。
    assert!(
        clean.contains("\u{1f504} Running List all files (Bash, tokens:5,000)"),
        "expected task progress in: {}",
        clean
    );
}

#[test]
fn process_task_progress_without_usage_keeps_the_short_form() {
    // usage を持たない形式では 0 トークンを捏造せず、従来どおりツール名だけを出す。
    let input = r#"{"type":"system","subtype":"task_progress","task_id":"abc","description":"Running List all files","last_tool_name":"Bash"}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("\u{1f504} Running List all files (Bash)"),
        "expected task progress in: {}",
        clean
    );
    assert!(
        !clean.contains("tokens:"),
        "usage が無いのにトークンを出すべきでない: {}",
        clean
    );
}

#[test]
fn process_task_progress_breaks_open_thinking_line() {
    // 実ログでは思考 delta の途中に system/task_progress が到着する。開いている思考行を
    // 閉じずに直接表示すると、進捗が「💭 」の直後へ連結され、後続 delta の表示も崩れる。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"検討中"}}}"#,
        r#"{"type":"system","subtype":"task_progress","task_id":"abc","tool_use_id":"tu1","description":"Running checks","last_tool_name":"Bash"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"続行"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    // 本文が届く思考（ナレーション）は本文を書き、割り込み後の続きは `↳ ` で示す。
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(
        clean, "💭 検討中\n  🔄 Running checks (Bash)\n💭 \u{21b3} 続行\n",
        "system 通知の前後で思考行が独立しているべき"
    );
}

#[test]
fn process_ignored_system_event_keeps_open_text_line() {
    // thinking_tokens など表示しない system イベントでは、バッファが空のままなので
    // 開いている本文行を閉じず、前後の text delta を連続して表示する。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"前半"}}}"#,
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":100}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"後半"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    assert_eq!(strip_ansi(&run_process(&input)), "前半後半\n");
}

#[test]
fn process_task_notification_completed() {
    let input = [
            r#"{"type":"system","subtype":"task_notification","task_id":"abc","tool_use_id":"tu1","status":"completed","summary":"コードベースの徹底レビュー","usage":{"total_tokens":141902,"tool_uses":47,"duration_ms":158066}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{2705}"),
        "expected completion mark in: {}",
        clean
    );
    assert!(
        clean.contains("コードベースの徹底レビュー"),
        "expected summary in: {}",
        clean
    );
    assert!(clean.contains("2m 38s"), "expected duration in: {}", clean);
    assert!(
        clean.contains("141,902 tokens"),
        "expected token count in: {}",
        clean
    );
}

#[test]
fn process_task_notification_completed_without_usage_omits_zero_values() {
    // 実データでは usage が無い完了通知が多いため、未提供値を 0 として表示しない。
    let input = r#"{"type":"system","subtype":"task_notification","task_id":"abc","tool_use_id":"tu1","status":"completed","summary":"Fetch latest from remote"}"#;

    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{2705} Fetch latest from remote"),
        "expected completion summary in: {}",
        clean
    );
    assert!(
        !clean.contains("0m 0s"),
        "missing duration must not be shown as zero: {}",
        clean
    );
    assert!(
        !clean.contains("0 tokens"),
        "missing token count must not be shown as zero: {}",
        clean
    );
}

#[test]
fn process_task_notification_failed() {
    let input = [
            r#"{"type":"system","subtype":"task_notification","task_id":"abc","tool_use_id":"tu1","status":"failed","summary":"","usage":{"total_tokens":500,"tool_uses":1,"duration_ms":5000}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{274c} Task failed"),
        "expected failure mark in: {}",
        clean
    );
}

#[test]
fn process_task_notification_failed_shows_actual_summary() {
    // 実データの failed 通知には原因を含む summary があるため捨てずに表示する。
    let input = r#"{"type":"system","subtype":"task_notification","task_id":"abc","tool_use_id":"tu1","status":"failed","output_file":"/tmp/task.output","summary":"Agent failed because the review process exited with status 1"}"#;

    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("Task failed: Agent failed because the review process exited"));
}

#[test]
fn process_task_notification_stopped_with_summary() {
    // TaskStop 経由で停止された場合: summary 付きで表示する
    let input = r#"{"type":"system","subtype":"task_notification","task_id":"bnrpvucd1","tool_use_id":"tu1","status":"stopped","output_file":"","summary":"Codex review completion (output file growth)","usage":{"total_tokens":1000,"tool_uses":2,"duration_ms":12000}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{23f9} Task stopped:"),
        "expected stop mark in: {}",
        clean
    );
    assert!(
        clean.contains("Codex review completion"),
        "expected summary in: {}",
        clean
    );
    assert!(clean.contains("0m 12s"), "expected duration in: {}", clean);
}

#[test]
fn process_task_notification_stopped_without_summary() {
    // summary が無くても停止イベントは表示する
    let input = r#"{"type":"system","subtype":"task_notification","task_id":"x","tool_use_id":"t","status":"stopped","summary":"","usage":{"total_tokens":0,"tool_uses":0,"duration_ms":3000}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{23f9} Task stopped"),
        "expected stop mark in: {}",
        clean
    );
    assert!(clean.contains("0m 3s"), "expected duration in: {}", clean);
}

#[test]
fn process_task_notification_stopped_without_usage_omits_zero_duration() {
    let input = r#"{"type":"system","subtype":"task_notification","task_id":"x","tool_use_id":"t","status":"stopped","summary":"Manual stop"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("Task stopped: Manual stop"),
        "expected stop summary in: {}",
        clean
    );
    assert!(
        !clean.contains("0m 0s"),
        "missing duration must not be shown as zero: {}",
        clean
    );
}

#[test]
fn process_task_updated_completed_shows_status() {
    // 実データに出る task_updated は task_notification とは別の完了通知として表示する
    let input = r#"{"type":"system","subtype":"task_updated","task_id":"abc","patch":{"status":"completed","end_time":1776959941297}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("\u{2705} Task completed"),
        "expected task_updated completion in: {}",
        clean
    );
}

#[test]
fn process_task_updated_killed_is_shown_as_failure() {
    // 実データに出る killed は正常な状態遷移ではなく終了失敗として強調する。
    let input =
        r#"{"type":"system","subtype":"task_updated","task_id":"abc","patch":{"status":"killed"}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("\u{274c} Task killed"));
}

#[test]
fn process_system_notification_shows_text_and_key() {
    // stop hook などの即時通知は無視せずエラーとして見えるようにする
    let input = r#"{"type":"system","subtype":"notification","key":"stop-hook-error","text":"Stop hook error occurred","priority":"immediate"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("Notification: Stop hook error occurred"),
        "expected notification text in: {}",
        clean
    );
    assert!(
        clean.contains("stop-hook-error"),
        "expected notification key in: {}",
        clean
    );
}

#[test]
fn process_hook_progress_shows_output() {
    // 実データでは hook_progress にタイムアウトなどの stderr が入る
    let input = r#"{"type":"system","subtype":"hook_progress","hook_name":"SessionStart:startup","hook_event":"SessionStart","stderr":"[ai-analytics-hook] request timeout\n","output":"[ai-analytics-hook] request timeout\n"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("Hook SessionStart:startup"),
        "expected hook name in: {}",
        clean
    );
    assert!(
        clean.contains("[ai-analytics-hook] request timeout"),
        "expected hook output in: {}",
        clean
    );
}

#[test]
fn process_hook_response_shows_success_with_stderr() {
    // exit_code 0 でも stderr/output がある場合は診断情報として表示する
    let input = r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","hook_event":"SessionStart","outcome":"success","exit_code":0,"stderr":"[ai-analytics-hook] Error: socket hang up\n","output":"[ai-analytics-hook] Error: socket hang up\n"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("outcome:success"),
        "expected hook outcome in: {}",
        clean
    );
    assert!(
        clean.contains("exit:0"),
        "expected hook exit code in: {}",
        clean
    );
    assert!(
        clean.contains("socket hang up"),
        "expected hook stderr in: {}",
        clean
    );
}

#[test]
fn process_hook_response_success_without_output_is_silent() {
    let input = r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","hook_event":"SessionStart","outcome":"success","exit_code":0,"stdout":"","stderr":"","output":""}"#;
    let output = run_process(input);

    assert!(
        output.is_empty(),
        "expected silent hook response: {}",
        output
    );
}

#[test]
fn process_hook_events_are_silently_ignored() {
    let input = [
            r#"{"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":"SessionStart:startup"}"#,
            r#"{"type":"system","subtype":"hook_response","hook_id":"h1","hook_name":"SessionStart:startup","exit_code":0}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"OK"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(!clean.contains("hook"), "hook events should be silent");
    assert!(clean.contains("OK"), "text should still appear");
}

#[test]
fn process_schedule_wakeup_shows_detail_from_partial_json() {
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"ScheduleWakeup","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"delaySeconds\":90,\"reason\":\"codex レビュー結果を待つため少し待機\",\"prompt\":\"codex レビューの結果を確認して、テスト追加に進む\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("ScheduleWakeup"));
    assert!(clean.contains("90s (codex レビュー結果を待つため少し待機)"));
}

#[test]
fn cache_write_5m_returns_zero_when_only_1h_exists() {
    // 1hキャッシュのみ存在する場合、5mは0を返す（二重表示の防止）
    let usage = UsageSummary {
        cache_creation_input_tokens: 20000,
        cache_creation_1h_input_tokens: 20000,
        ..Default::default()
    };
    assert_eq!(usage.cache_write_5m_tokens(), 0);
}

#[test]
fn cache_write_5m_returns_5m_when_both_exist() {
    // 5mと1hの両方が存在する場合、5mの値を返す
    let usage = UsageSummary {
        cache_creation_input_tokens: 15000,
        cache_creation_5m_input_tokens: 5000,
        cache_creation_1h_input_tokens: 10000,
        ..Default::default()
    };
    assert_eq!(usage.cache_write_5m_tokens(), 5000);
}

#[test]
fn cache_write_5m_fallback_when_no_breakdown() {
    // 内訳が存在しない場合は合計値をフォールバック
    let usage = UsageSummary {
        cache_creation_input_tokens: 8000,
        ..Default::default()
    };
    assert_eq!(usage.cache_write_5m_tokens(), 8000);
}

#[test]
fn process_api_retry_shows_attempt_info() {
    let input = r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"error":"server_error","error_status":503}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("1/10"),
        "試行回数が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("server_error"),
        "エラー種別が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("503"),
        "HTTPステータスが表示されるべき: {}",
        clean
    );
}

#[test]
fn process_api_retry_null_status() {
    let input = r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"error":"unknown","error_status":null}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("2/10"),
        "試行回数が表示されるべき: {}",
        clean
    );
    assert!(
        !clean.contains("("),
        "null ステータスは括弧なしで表示されるべき: {}",
        clean
    );
}

#[test]
fn process_stream_event_ping_is_silent() {
    // 実データに頻出する {"type":"stream_event","event":{"type":"ping"}} は
    // 静かに無視され、後続イベントの出力に影響しないことを確認する。
    let input = [
            r#"{"type":"stream_event","event":{"type":"ping"}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"OK"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        ]
        .join("\n");
    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.to_lowercase().contains("ping"),
        "ping イベントは表示されるべきでない: {}",
        clean
    );
    assert!(clean.contains("OK"), "後続テキストは表示されるべき");
}

#[test]
fn process_async_agent_launch_shows_async_marker_and_agent_id() {
    // Agent を run_in_background=true で起動した async-launched 応答が
    // tool 完了行で [async, agent-id:..., output-file:readable] として表示されることを確認。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tu_async","name":"Agent","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"description\":\"bg task\",\"run_in_background\":true}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"tu_async","type":"tool_result","content":"Async agent launched successfully."}]},"tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"a32bc162897eb706d","outputFile":"/tmp/agent.output","canReadOutputFile":true}}"#,
        ]
        .join("\n");
    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("\u{2713} Agent"), "{clean}");
    assert!(clean.contains("async"), "{clean}");
    assert!(clean.contains("output-file:readable"), "{clean}");
    // 後続の SendMessage と対応付けるため、実ログの agentId も表示する。
    assert!(clean.contains("agent-id:a32bc162897eb706d"), "{clean}");
}

#[test]
fn process_task_update_status_only_omits_updated_field() {
    // TaskUpdate で status のみ変更したケースは statusChange のみ表示され、updated: は出ない。
    let input = [
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tu_up","name":"TaskUpdate","input":{}}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"taskId\":\"1\",\"status\":\"completed\"}"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"tu_up","type":"tool_result","content":"updated"}]},"tool_use_result":{"updatedFields":["status"],"statusChange":{"from":"pending","to":"completed"}}}"#,
        ]
        .join("\n");
    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("status:pending->completed"), "{clean}");
    assert!(!clean.contains("updated:"), "{clean}");
}

#[test]
fn process_system_status_subtype_is_silent() {
    // 実データに頻出する {"type":"system","subtype":"status","status":"requesting"} は
    // 表示するとノイズになるため、サイレントに無視されること。
    let input = r#"{"type":"system","subtype":"status","status":"requesting","uuid":"abc","session_id":"s1"}"#;
    let output = run_process(input);
    assert!(
        output.is_empty(),
        "system.subtype=status は表示されるべきでない: {}",
        output
    );
}

#[test]
fn process_system_thinking_tokens_subtype_is_silent() {
    // 実データに高頻度（1 セッションで数千件）で出る thinking_tokens は、
    // thinking_delta のドット進捗表示と result.usage の最終集計と重複するため、
    // サイレントに無視されること。estimated_tokens はセッション累積の推定値で、
    // 個別の thinking ブロックには紐付けられない。
    let input = r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":50,"estimated_tokens_delta":50,"uuid":"abc","session_id":"s1"}"#;
    let output = run_process(input);
    assert!(
        output.is_empty(),
        "system.subtype=thinking_tokens は表示されるべきでない: {}",
        output
    );
}

#[test]
fn process_system_background_tasks_changed_is_silent() {
    let input = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"id":"task-1","status":"running"}],"uuid":"abc","session_id":"s1"}"#;
    let output = run_process(input);
    assert!(
        output.is_empty(),
        "system.subtype=background_tasks_changed は表示されるべきでない: {}",
        output
    );
}

#[test]
fn usage_summary_merge_from_none_is_noop() {
    // None 値を渡しても既存の値が変わらないことを確認する
    let mut usage = UsageSummary {
        input_tokens: 100,
        output_tokens: 50,
        ..Default::default()
    };
    usage.merge_from_value(None);
    assert_eq!(usage.input_tokens, 100);
    assert_eq!(usage.output_tokens, 50);
}

#[test]
fn usage_summary_merge_overrides_with_latest() {
    // result イベントの値が最終累計値として優先される（累積ではなく上書き）。
    let v_first: serde_json::Value =
        serde_json::from_str(r#"{"input_tokens":10,"output_tokens":5}"#).unwrap();
    let v_last: serde_json::Value =
        serde_json::from_str(r#"{"input_tokens":100,"output_tokens":50}"#).unwrap();
    let mut usage = UsageSummary::default();
    usage.merge_from_value(Some(&v_first));
    usage.merge_from_value(Some(&v_last));
    assert_eq!(usage.input_tokens, 100, "最終値で上書きされるべき");
    assert_eq!(usage.output_tokens, 50);
}

// --- 非 UTF-8 入力と、割り込みイベントの行分離 ---

#[test]
fn invalid_utf8_line_does_not_abort_the_stream() {
    // `BufRead::lines()` は非 UTF-8 バイトを含む行で Err(InvalidData) を返す。
    // そこで中断すると以降の正常な JSON も失われ、format-stream が非ゼロ終了して
    // タスクが failed 扱いになるうえ、パイプ切断で claude 本体まで巻き添えになる。
    // 該当行だけ置換文字にして読み進める。
    let mut input = Vec::new();
    input.extend_from_slice(br#"{"type":"system","subtype":"init","model":"before"}"#);
    input.push(b'\n');
    input.extend_from_slice(&[0xff, 0xfe]);
    input.extend_from_slice(b" junk\n");
    input.extend_from_slice(br#"{"type":"system","subtype":"init","model":"after"}"#);
    input.push(b'\n');
    input.extend_from_slice(br#"{"type":"result","total_cost_usd":1.5}"#);
    input.push(b'\n');

    let (output, ok) = run_process_bytes(&input, None);
    assert!(ok, "非 UTF-8 バイトで中断してはいけない");
    let clean = strip_ansi(&output);
    assert!(clean.contains("Session before"), "{clean}");
    assert!(
        clean.contains("Session after"),
        "不正バイトの後続イベントも処理されるべき: {clean}"
    );
    assert!(
        clean.contains("$1.5000"),
        "result も処理されるべき: {clean}"
    );
}

#[test]
fn invalid_utf8_line_is_preserved_in_raw_log() {
    // --raw-output は生ログの保全が目的なので、行が失われないことを確認する。
    let tmp = tempfile::TempDir::new().expect("temp dir should be created");
    let raw = tmp.path().join("raw.jsonl");
    let mut input = Vec::new();
    input.extend_from_slice(br#"{"type":"system","subtype":"init","model":"a"}"#);
    input.push(b'\n');
    input.extend_from_slice(&[0xff]);
    input.push(b'\n');
    input.extend_from_slice(br#"{"type":"result","total_cost_usd":2.0}"#);
    input.push(b'\n');

    let (_, ok) = run_process_bytes(&input, Some(&raw));
    assert!(ok);
    let saved = std::fs::read_to_string(&raw).expect("raw log should be readable");
    assert_eq!(saved.lines().count(), 3, "全行が保存されるべき: {saved:?}");
}

#[test]
fn tool_result_does_not_glue_onto_open_thinking_line() {
    // 思考ブロックは改行なしで書き進めるため、非同期に届くツール完了行を直接書くと
    // `💭   ✓ WebFetch` のように同じ行へ連結される（実ログで 38 件観測）。
    let input = concat!(
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"considering"}}}"#,
        "\n",
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#,
        "\n"
    );
    let clean = strip_ansi(&run_process(input));
    assert!(
        !clean
            .lines()
            .any(|line| line.contains('💭') && line.contains('✓')),
        "思考行とツール完了行は別行になるべき: {clean:?}"
    );
}

#[test]
fn tool_progress_does_not_glue_onto_open_thinking_line() {
    // 長時間ツールのハートビートも本文ストリームと非同期に届く。
    let input = concat!(
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"considering"}}}"#,
        "\n",
        r#"{"type":"tool_progress","tool_name":"Bash","elapsed_time_seconds":30}"#,
        "\n"
    );
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("Bash running (30s)"), "{clean}");
    assert!(
        !clean
            .lines()
            .any(|line| line.contains('💭') && line.contains('⏱')),
        "思考行と進捗行は別行になるべき: {clean:?}"
    );
}

#[test]
fn ignored_tool_progress_keeps_open_line_intact() {
    // 表示対象外（tool_name 欠落）のときは余計な改行を増やさない。
    let input = concat!(
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text"}}}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"I"}}}"#,
        "\n",
        r#"{"type":"tool_progress","elapsed_time_seconds":30}"#,
        "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"'ll go"}}}"#,
        "\n"
    );
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("I'll go"),
        "無視イベントで本文を分断してはいけない: {clean:?}"
    );
}

// --- 非 JSON 行（`2>&1` で合流した stderr / ラッパーバナー）の割り込み ---

/// タスクスクリプトは `claude ... 2>&1 | format-stream` で stderr を同じパイプへ
/// 合流させるため、`API Error: ...` のような非 JSON 行が思考ブロックの途中に届く。
/// 開いている行を閉じずに書くと `💭 ..API Error: ...` の形で連結され、行末のリセットが
/// dim を打ち消して以降の進捗表示まで崩れる。
#[test]
fn process_non_json_line_breaks_open_thinking_line() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":100}}}"#,
        "API Error: Connection closed mid-response.",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":100}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(
        clean.contains("💭 ..\nAPI Error: Connection closed mid-response.\n💭 "),
        "非 JSON 行の前後で思考行が独立しているべき: {clean:?}"
    );
}

/// 開いているテキスト行の途中に非 JSON 行が届いた場合も、本文へ連結しない。
#[test]
fn process_non_json_line_breaks_open_text_line() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"I"}}}"#,
        "npm warn deprecated foo@1.0.0",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"'ll do it"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(
        clean.contains("I\nnpm warn deprecated foo@1.0.0\n"),
        "非 JSON 行がテキスト本文へ連結されないこと: {clean:?}"
    );
    assert!(clean.contains("'ll do it"), "{clean:?}");
}

/// ブロックを開いていない状態の非 JSON 行は、余計な改行を足さずそのまま出す
/// （実データのラッパーバナーはセッション先頭に 1 行だけ届く）。
#[test]
fn process_non_json_line_without_open_block_is_not_padded() {
    let output = run_process("claude-wrapper: CLAUDE_CONFIG_DIR=~/.claude\n");
    assert_eq!(output, "claude-wrapper: CLAUDE_CONFIG_DIR=~/.claude\n");
}

// --- 思考進捗ドット（estimated_tokens 経路） ---

/// 実データ形式（本文は空文字、進捗は estimated_tokens）でドットが出ること。
/// 本文バイト数だけを見ていた頃は実データ 7,504 件すべてでドットが 0 個になり、
/// 中身のない `💭 ` 行だけが並んでいた。
#[test]
fn process_thinking_dots_come_from_estimated_tokens() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":50}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":100}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":null}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(clean.contains("💭 ..."), "50+100 で 3 ドット: {clean:?}");
    assert!(!clean.contains("💭 ...."), "null で増えないこと: {clean:?}");
}

/// 進捗を何も報せないデルタ（本文なし・estimated_tokens なし）だけで終わる思考
/// ブロックでは、中身のない `💭 ` 行を出さない。
#[test]
fn process_thinking_without_progress_signal_emits_nothing() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":null}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(!clean.contains('\u{1f4ad}'), "{clean:?}");
}

// --- 合成 user メッセージ（hook feedback） ---

/// Stop フックが exit 2 / タイムアウトで終わると、その内容が合成 user メッセージとして
/// 差し戻される。`hook_response` にも `notification` にも現れないため、これを表示しないと
/// 無人実行で自動コミットが走らなかった理由をログから追えない。
#[test]
fn process_shows_stop_hook_feedback_from_synthetic_user_message() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Stop hook feedback:\n⏱ Stop hook timed out after 120s: cargo"}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("⚠ Hook feedback (Stop): ⏱ Stop hook timed out after 120s: cargo"),
        "{clean:?}"
    );
}

/// `<Event> hook feedback:` は Stop 以外の hook_event でも同じ形で組み立てられる。
#[test]
fn process_shows_hook_feedback_for_other_hook_events() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"PostToolUse:Bash hook feedback:\nblocked by policy"}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("⚠ Hook feedback (PostToolUse:Bash): blocked by policy"),
        "{clean:?}"
    );
}

/// 小文字化でバイト長が伸びる文字（`İ` U+0130 → `i` + U+0307）がマーカーの前に
/// あっても panic しない。`to_lowercase()` した別文字列のバイト位置を元文字列へ
/// 流用していた頃は、範囲外スライスで panic → パイプが閉じて上流の `claude` が
/// SIGPIPE で死ぬ経路だった。
#[test]
fn process_hook_feedback_with_lengthening_lowercase_does_not_panic() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"İşlem hook feedback:\nblocked"}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("Hook feedback (İşlem): blocked"),
        "{clean:?}"
    );
}

/// 小文字化でバイト長が縮む文字（`K` KELVIN SIGN U+212A → `k`）でも panic しない。
/// 旧実装ではマルチバイト文字の途中を指して非文字境界スライスになっていた。
#[test]
fn process_hook_feedback_with_shortening_lowercase_does_not_panic() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"K hook feedback: blocked"}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("Hook feedback"), "{clean:?}");
    assert!(clean.contains("blocked"), "{clean:?}");
}

/// マーカーの照合は ASCII の大文字小文字を無視する（旧 `to_lowercase()` の意図を保つ）。
#[test]
fn process_hook_feedback_matches_marker_case_insensitively() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Stop Hook Feedback: blocked"}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("Hook feedback (Stop): blocked"), "{clean:?}");
}

/// スキル本文の注入も `isSynthetic` で届くが、SKILL.md 全文を含んで巨大になり
/// `Skill` ツール行と重複するため表示しない。
#[test]
fn process_ignores_synthetic_skill_body_injection() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /skills/web-research\n\n# Web Research Skill\n\n本文..."}]},"isSynthetic":true}"#;

    let clean = strip_ansi(&run_process(input));
    assert_eq!(clean, "", "スキル本文は表示しない: {clean:?}");
}

/// `isSynthetic` でない通常の user メッセージ（初回プロンプト等）は表示しない。
#[test]
fn process_ignores_non_synthetic_user_text() {
    let input = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Stop hook feedback:\nshould not show"}]}}"#;

    let clean = strip_ansi(&run_process(input));
    assert_eq!(clean, "", "{clean:?}");
}

/// 開いている思考行の途中に届いても、独立した行として書く。
#[test]
fn process_hook_feedback_breaks_open_thinking_line() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":50}}}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Stop hook feedback:\nhook error"}]},"isSynthetic":true}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(
        clean.contains("💭 .\n  ⚠ Hook feedback (Stop): hook error\n"),
        "{clean:?}"
    );
}

/// サブエージェント内部のツール使用は `assistant` イベントにしか現れない
/// （`stream_event` は実データ 98,061 件すべてが `parent_tool_use_id: null` の
/// メインループ専用）。これを表示しないと、ツール完了行の 44% が
/// `✓ Bash @<タスク名>` だけになり、何のコマンドを打ったのかが消える。
#[test]
fn subagent_tool_use_is_shown_with_input_and_attribution() {
    let input = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","subagent_type":"general-purpose","task_description":"AI モジュールのバグレビュー","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"cargo test --all","description":"テストを実行"}}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("\u{1f527} Bash @AI モジュールのバグレビュー"),
        "{clean}"
    );
    assert!(clean.contains("cargo test --all"), "{clean}");
}

/// メインループの assistant は `stream_event` と同じ内容を再送するだけなので、
/// ここで書くと 1 ツールにつき 🔧 行が 2 本出る。
#[test]
fn main_loop_assistant_tool_use_is_not_duplicated() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tu_1","name":"Bash","input":{}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"ls"}}]}}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(
        clean.matches("\u{1f527} Bash").count(),
        1,
        "メインループのツール行が二重に出ている: {clean}"
    );
}

/// `--include-partial-messages` が同一 message id を再送しても、ツール使用 id で
/// 重複排除するので 🔧 行は 1 本に保たれる（完了行との対応が崩れない）。
#[test]
fn subagent_tool_use_is_deduplicated_by_tool_id() {
    let event = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","subagent_type":"Explore","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tu_1","name":"Read","input":{"file_path":"/repo/a.rs"}}]}}"#;
    let clean = strip_ansi(&run_process(&[event, event].join("\n")));
    assert_eq!(clean.matches("\u{1f527} Read").count(), 1, "{clean}");
}

/// サブエージェントの最終レポートは `assistant` の text にしかなく、
/// `task_notification.summary` は 60 文字に切られ、`✓ Agent` の完了行も
/// メタデータを持つため要約フォールバックに乗らない。全文は 363KB あるので
/// ブロックごとに 1 行へ畳む。
#[test]
fn subagent_text_is_summarized_into_one_line() {
    let input = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","subagent_type":"general-purpose","task_description":"レビュー","message":{"id":"msg_1","content":[{"type":"text","text":"Review scope\n\n対象ファイルを確認しました。"}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("\u{1f4ac} @レビュー Review scope"),
        "{clean}"
    );
    // 1 ブロック 1 行に畳む（本文の改行をそのまま流さない）。
    let line_count = clean.lines().filter(|l| l.contains('\u{1f4ac}')).count();
    assert_eq!(line_count, 1, "{clean}");
}

/// メインループの text は `stream_event` で逐次出ているので、ここでは出さない。
#[test]
fn main_loop_assistant_text_is_not_echoed() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"メインループの応答"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"text","text":"メインループの応答"}]}}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert!(!clean.contains('\u{1f4ac}'), "{clean}");
    assert_eq!(clean.matches("メインループの応答").count(), 1, "{clean}");
}

/// API リトライ後は通常のメインループでも `message_start` が欠けることがある。
#[test]
fn unstreamed_main_message_keeps_text_tool_and_diff() {
    let text_event = r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"text","text":"修正を適用します。"}]}}"#;
    let tool_event = r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tool_1","name":"Edit","input":{"file_path":"/tmp/example.rs","old_string":"before","new_string":"after"}}]}}"#;
    let input = [text_event, text_event, tool_event, tool_event].join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(clean.matches("修正を適用します。").count(), 1, "{clean}");
    assert_eq!(clean.matches("🔧 Edit").count(), 1, "{clean}");
    assert!(clean.contains("/tmp/example.rs"), "{clean}");
    assert!(clean.contains("- before"), "{clean}");
    assert!(clean.contains("+ after"), "{clean}");
}

/// 実ログではトップレベルの API エラーに `stream_event` が無く、従来は本文が消えていた。
#[test]
fn main_loop_api_error_message_is_shown_once() {
    let event = r#"{"type":"assistant","is_api_error_message":true,"error":"rate_limit","uuid":"event_1","message":{"id":"msg_1","content":[{"type":"text","text":"You've hit your session limit · resets 2:30pm"}]}}"#;
    let clean = strip_ansi(&run_process(&[event, event].join("\n")));
    assert_eq!(
        clean
            .matches("API error: You've hit your session limit")
            .count(),
        1
    );
    assert!(clean.contains("resets 2:30pm"), "{clean}");
}

#[test]
fn subagent_api_error_is_marked_as_error_instead_of_regular_text() {
    let input = r#"{"type":"assistant","is_api_error_message":true,"error":"rate_limit","parent_tool_use_id":"parent_1","task_description":"調査","message":{"id":"msg_1","content":[{"type":"text","text":"Session limit reached"}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("API error @調査: Session limit reached"),
        "{clean}"
    );
    assert!(!clean.contains("💬"), "{clean}");
}

// --- 思考のナレーション（`thinking_display: "updates"`） ---
// 実データでは思考ブロックの約 35% が `thinking` に本文（進捗の要約）を持つ。ドットに
// 数えていた頃は、ナレーションが整形済みログに 1 件も残っていなかった。

/// メインループのナレーションは、デルタに分かれて届いても 1 本の `💭` 行になり、
/// 末尾の `\n\n` で空行を作らない。同じメッセージの assistant が再送しても重複しない。
#[test]
fn main_loop_narration_is_written_as_one_thinking_line() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1"}},"thinking_display":"updates"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}},"thinking_display":"updates"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"リモート同期は完了済みで、"}},"thinking_display":"updates"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"次はライブラリを更新します。\n\n"}},"thinking_display":"updates"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"c2ln"}}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"リモート同期は完了済みで、次はライブラリを更新します。\n\n","signature":"c2ln"}]},"narration_block_indexes":[0],"thinking_display":"updates","thinking_duration_ms":433}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(
        clean, "💭 リモート同期は完了済みで、次はライブラリを更新します。\n",
        "{clean:?}"
    );
}

/// 伏せられた思考（本文が空で `estimated_tokens` だけ）は従来どおりドットで示す。
#[test]
fn redacted_thinking_still_shows_progress_dots() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":100}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":null}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");
    assert_eq!(strip_ansi(&run_process(&input)), "💭 ..\n");
}

/// サブエージェントの思考は assistant にしか届かない。本文のあるブロックだけを
/// タスク名付きの 1 行にし、再送では重複させない。伏せられたブロックは何も書かない。
#[test]
fn subagent_narration_is_written_with_attribution() {
    let narration = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","subagent_type":"general-purpose","task_description":"依存更新","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"更新対象を確認しました。\n\n次はビルドを検証します。\n\n","signature":"c2ln"}]},"narration_block_indexes":[0]}"#;
    let redacted = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","subagent_type":"general-purpose","task_description":"依存更新","message":{"id":"msg_2","content":[{"type":"thinking","thinking":"","signature":"c2ln"}]}}"#;
    let clean = strip_ansi(&run_process(&[narration, narration, redacted].join("\n")));
    assert_eq!(
        clean, "  💭 @依存更新 更新対象を確認しました。 次はビルドを検証します。\n",
        "{clean:?}"
    );
}

/// サブエージェントのナレーションは 200 文字で切り、省略記号を付ける。
#[test]
fn subagent_narration_is_bounded() {
    let long = "あ".repeat(300);
    let input = format!(
        r#"{{"type":"assistant","parent_tool_use_id":"toolu_parent","task_description":"調査","message":{{"id":"msg_1","content":[{{"type":"thinking","thinking":"{long}"}}]}}}}"#
    );
    let clean = strip_ansi(&run_process(&input));
    let body = clean
        .trim_end()
        .strip_prefix("  💭 @調査 ")
        .unwrap_or_else(|| panic!("{clean:?}"));
    assert_eq!(body.chars().count(), 201, "200 文字 + 省略記号");
    assert!(body.ends_with('\u{2026}'));
}

/// ストリームを伴わないメインの応答（API リトライ後）でも、ナレーションを本文・ツールと
/// 同じ順で補う。
#[test]
fn unstreamed_main_message_keeps_narration_before_text() {
    let input = r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"差分を確かめてから直します。\n\n"},{"type":"text","text":"修正を適用します。"}]}}"#;
    let clean = strip_ansi(&run_process(&[input, input].join("\n")));
    assert_eq!(
        clean, "💭 差分を確かめてから直します。\n修正を適用します。\n",
        "{clean:?}"
    );
}

/// 帰属情報が無い（＝サブエージェントと判別できない）assistant は従来どおり素通し。
#[test]
fn assistant_without_attribution_is_not_treated_as_subagent() {
    let input = r#"{"type":"assistant","parent_tool_use_id":"toolu_parent","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"ls"}}]}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(!clean.contains('\u{1f527}'), "{clean}");
}
#[test]
fn command_lifecycle_reports_only_cancellation() {
    // 実ログでは開始・完了とは別に cancelled が届き、result 自体には現れない。
    let input = [
        r#"{"type":"command_lifecycle","state":"started","command_uuid":"command-1"}"#,
        r#"{"type":"command_lifecycle","state":"completed","command_uuid":"command-1"}"#,
        r#"{"type":"command_lifecycle","state":"started","command_uuid":"command-2"}"#,
        r#"{"type":"command_lifecycle","state":"cancelled","command_uuid":"command-2"}"#,
    ]
    .join("\n");
    let out = strip_ansi(&run_process(&input));
    assert_eq!(out.trim(), "⚠ Command cancelled");
}

#[test]
fn command_cancellation_closes_an_open_text_line_and_keeps_the_raw_event() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = tmp.path().join("events.jsonl");
    let input = concat!(
        "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Working\"}}}\n",
        "{\"type\":\"command_lifecycle\",\"state\":\"cancelled\"}\n",
    );
    let out = strip_ansi(&run_process_with_raw_log(input, Some(&raw)));
    assert!(out.contains("Working\n"), "{out:?}");
    assert!(out.contains("  ⚠ Command cancelled\n"), "{out:?}");
    assert_eq!(std::fs::read_to_string(raw).unwrap(), input);
}

#[test]
fn command_lifecycle_ignores_unknown_or_invalid_states() {
    let input = [
        r#"{"type":"command_lifecycle","state":"unknown"}"#,
        r#"{"type":"command_lifecycle","state":true}"#,
        r#"{"type":"command_lifecycle","state":null}"#,
        r#"{"type":"command_lifecycle"}"#,
    ]
    .join("\n");
    assert!(run_process(&input).is_empty());
}

/// Claude Code は同じセッションの `init` をターンごとに出す（実データで 1 プロセス最大 8 回）。
/// 同じ内容の繰り返しは出さず、「セッションにつき 1 行」を保つ。内容が変われば出す。
#[test]
fn repeated_session_init_is_shown_once() {
    let init = |session: &str, mode: &str| {
        format!(
            r#"{{"type":"system","subtype":"init","session_id":"{session}","model":"claude-opus-5-5","claude_code_version":"2.1.312","permissionMode":"{mode}","tools":[]}}"#
        )
    };
    let input = [
        init("s1", "bypassPermissions"),
        init("s1", "bypassPermissions"),
        init("s1", "bypassPermissions"),
        init("s1", "default"),
        init("s2", "default"),
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(
        clean,
        "  ℹ Session claude-opus-5-5 (v2.1.312, bypassPermissions)\n\
         \x20 ℹ Session claude-opus-5-5 (v2.1.312, default)\n\
         \x20 ℹ Session claude-opus-5-5 (v2.1.312, default)\n",
        "{clean:?}"
    );
}

/// 整形器が付ける装飾（SGR）以外のエスケープシーケンスが出力に無いことを確かめる。
fn assert_no_foreign_escapes(output: &str) {
    for needle in [
        "\x1b[2J",
        "\x1b[3J",
        "\x1b[H",
        "\x1b[?1049h",
        "\x1b]",
        "\x07",
        "\u{9b}",
    ] {
        assert!(!output.contains(needle), "{needle:?} in {output:?}");
    }
}

/// ツールの出力（Bash の stdout・失敗時の本文）のエスケープシーケンスは、完了行に素通しに
/// しない。実データでは `make help` の色付きの出力がそのまま出ており、画面消去・代替画面・
/// OSC 52（クリップボード）・OSC 2（ペインのタイトル）も通っていた。
#[test]
fn tool_output_escape_sequences_do_not_reach_the_pane() {
    let input = [
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]},"tool_use_result":{"stdout":"\u001b[?1049h\u001b[H\u001b[2J\u001b]2;owned\u0007\u001b[36mhello\u001b[0m"}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"\u001b]52;c;ZWNobw==\u0007build failed\u001b[3J","is_error":true}]}}"#,
    ]
    .join("\n");
    let output = run_process(&input);
    assert_no_foreign_escapes(&output);
    let clean = strip_ansi(&output);
    assert!(clean.contains("stdout:hello"), "{clean:?}");
    assert!(clean.contains("build failed"), "{clean:?}");
}

/// 本文のデルタ・ストリームを伴わない本文・JSON 以外の行・Edit の差分・API リトライの
/// エラー文も、改行は残したまま制御文字を取り除く。
#[test]
fn raw_text_paths_drop_terminal_controls() {
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"start\u001b[2J "}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"line\u001b]0;title\u0007 one\r\nline two\n"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
        r#"{"type":"assistant","message":{"id":"msg_x","content":[{"type":"text","text":"unstreamed\u001b[H text"}]}}"#,
        "stderr line \u{1b}[?1049h with controls",
        r#"{"type":"assistant","parent_tool_use_id":"p","task_description":"edit","message":{"id":"msg_y","content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"/tmp/a.txt","old_string":"old\u001b[2J","new_string":"new\u001b]2;t\u0007"}}]}}"#,
        r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":3,"error":"boom\u001b[2J\nsecond line"}"#,
    ]
    .join("\n");
    let output = run_process(&input);
    assert_no_foreign_escapes(&output);
    let clean = strip_ansi(&output);
    assert!(clean.contains("start line one\nline two\n"), "{clean:?}");
    assert!(clean.contains("unstreamed text"), "{clean:?}");
    assert!(clean.contains("stderr line  with controls"), "{clean:?}");
    assert!(clean.contains("- old"), "{clean:?}");
    assert!(clean.contains("+ new"), "{clean:?}");
    assert!(
        clean.contains("API retry 1/3: boom second line"),
        "{clean:?}"
    );
}
