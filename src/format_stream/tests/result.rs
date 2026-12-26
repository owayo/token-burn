//! `result` イベントのフッター表示（コスト・トークン・モデル別使用量等）のテスト。

use super::*;

#[test]
fn input_only_results_show_main_and_per_model_usage() {
    for (usage, model, expected) in [
        (
            serde_json::json!({"input_tokens": 120}),
            serde_json::json!({"inputTokens": 120}),
            "in:120 out:0",
        ),
        (
            serde_json::json!({"cache_read_input_tokens": 120}),
            serde_json::json!({"cacheReadInputTokens": 120}),
            "in:0 out:0 cache_read:120",
        ),
    ] {
        let event = serde_json::json!({
            "type": "result", "usage": usage, "modelUsage": {"example": model, "unused": {}}
        });
        let clean = strip_ansi(&run_process(&event.to_string()));
        assert!(clean.contains("📊 in:120 out:0"), "{clean}");
        assert!(
            clean.contains(&format!("example $0.0000 ({expected})")),
            "{clean}"
        );
        assert!(!clean.contains("unused"), "{clean}");
    }
}

#[test]
fn result_metadata_is_confined_to_its_footer_line() {
    let label = "first\n\u{1b}[35msecond";
    let event = serde_json::json!({
        "type": "result", "model": label, "stop_reason": label,
        "usage": {"service_tier": label, "speed": label, "inference_geo": label},
        "modelUsage": {(label): {"outputTokens": 1}},
        "subagent_stats": {"spawned": 1, "by_type": {(label): 1}},
        "origin": {"kind": label}, "terminal_reason": label,
        "fast_mode_state": label, "fast_mode_disabled_reason": label,
        "permission_denials": [{"tool_name": label}]
    });
    let output = run_process(&event.to_string());
    assert!(!output.contains("\x1b[35m"));
    let clean = strip_ansi(&output);
    for expected in [
        "[first second:1]",
        "model first second",
        "stop first second",
        "tier:first second speed:first second geo:first second",
        "first second $0.0000",
        "fast_mode first second",
        "fast_mode disabled:first second",
        "origin first second",
        "terminal first second",
        "permission_denials 1 (first second)",
    ] {
        assert!(
            clean.contains(expected),
            "欠けている表示: {expected}\n{clean}"
        );
    }
}

#[test]
fn process_result_shows_terminal_reason_when_not_completed() {
    // terminal_reason が "completed" 以外の場合だけ表示する
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.05,"duration_ms":5000,"usage":{"input_tokens":100,"output_tokens":50},"terminal_reason":"interrupted","permission_denials":[]}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("terminal interrupted"), "got: {clean}");
}

#[test]
fn process_result_hides_terminal_reason_when_completed() {
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.05,"duration_ms":5000,"usage":{"input_tokens":100,"output_tokens":50},"terminal_reason":"completed","permission_denials":[]}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(!clean.contains("terminal"), "got: {clean}");
}

#[test]
fn process_result_shows_permission_denials_count() {
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.05,"duration_ms":5000,"usage":{"input_tokens":100,"output_tokens":50},"terminal_reason":"completed","permission_denials":[{"tool_name":"Bash"},{"tool_name":"Edit"}]}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("permission_denials 2"), "got: {clean}");
    assert!(
        clean.contains("permission_denials 2 (Bash, Edit)"),
        "got: {clean}"
    );
}

#[test]
fn process_result_hides_permission_denials_when_empty() {
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.05,"duration_ms":5000,"usage":{"input_tokens":100,"output_tokens":50},"terminal_reason":"completed","permission_denials":[]}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(!clean.contains("permission_denials"), "got: {clean}");
}

#[test]
fn process_result_shows_actual_subagent_stats_and_failures() {
    // 実 jsonl では top-level success でも配下の Agent が全件失敗するため、警告表示する。
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":6,"completed":0,"failed":6,"killed":{"user":0,"system":0,"parent":0},"refused":{"budget":0,"concurrency_limit":0,"depth_limit":0},"started_in_background":6,"spawned_by_subagents":1,"max_depth":2}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("⚠  subagents"), "got: {clean}");
    assert!(
        clean.contains("spawned:6 completed:0 failed:6"),
        "got: {clean}"
    );
    assert!(clean.contains("bg:6 nested:1 max-depth:2"), "got: {clean}");
}

#[test]
fn process_result_hides_empty_subagent_stats() {
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":0,"completed":0,"failed":0,"killed":{},"refused":{}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(!clean.contains("subagents"), "got: {clean}");
}

#[test]
fn process_result_saturates_subagent_counter_totals() {
    // 理由別カウンタの合計が u64 を超えても debug build で panic しない。
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":1,"completed":0,"failed":0,"killed":{"user":18446744073709551615,"system":1},"refused":{"budget":18446744073709551615,"depth_limit":1}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("killed:18,446,744,073,709,551,615"),
        "got: {clean}"
    );
    assert!(
        clean.contains("refused:18,446,744,073,709,551,615"),
        "got: {clean}"
    );
}

#[test]
fn process_result_shows_actual_thinking_token_breakdown() {
    // 実 jsonl の result.usage.output_tokens_details.thinking_tokens。
    // 出力トークンの内訳なので加算せず括弧で添える。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":100,"output_tokens":44892,"output_tokens_details":{"thinking_tokens":20705}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("in:100 out:44,892 (thinking:20,705)"),
        "{clean}"
    );
}

#[test]
fn process_result_hides_zero_thinking_tokens() {
    // 実 jsonl では thinking_tokens:0 が常設されるため、0 のときは表示しない。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":100,"output_tokens":50,"output_tokens_details":{"thinking_tokens":0}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("in:100 out:50"), "{clean}");
    assert!(!clean.contains("thinking:"), "{clean}");
}

#[test]
fn process_result_prefers_result_thinking_tokens_over_stream_delta() {
    // message_delta は API 呼び出し単独の値、result が最終累計。
    // 既存の usage と同じく result 側を最終値として優先する。
    let input = concat!(
        r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":10,"output_tokens_details":{"thinking_tokens":4}}}}"#,
        "\n",
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":100,"output_tokens":44892,"output_tokens_details":{"thinking_tokens":20705}}}"#
    );
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("(thinking:20,705)"), "{clean}");
    assert!(!clean.contains("thinking:4"), "{clean}");
}

#[test]
fn process_result_shows_session_total_when_subagents_consumed_tokens() {
    // 実 jsonl 20260828_004503/0003_astro-sight より。result.usage はメインループ分だけで、
    // modelUsage はサブエージェント込みの総計になる（cache_read で 5 倍の乖離）。
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":19,"completed":19,"failed":0},"usage":{"input_tokens":312,"output_tokens":78447,"cache_read_input_tokens":68069506,"cache_creation_input_tokens":148317},"modelUsage":{"claude-opus-5":{"costUSD":237.47,"inputTokens":2876,"outputTokens":1336407,"cacheReadInputTokens":335838930,"cacheCreationInputTokens":5489856}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("in:68,218,135 out:78,447"), "{clean}");
    assert!(
        clean.contains("total in:341,331,662 out:1,336,407 (incl. subagents)"),
        "{clean}"
    );
}

#[test]
fn process_result_shows_session_total_thinking_tokens() {
    // 実 jsonl 20260904_090738/0001_depup より。usage 側の thinking_tokens はメイン
    // ループ分（89,291）しか含まず、サブエージェント込みの思考は modelUsage の
    // thinkingTokens（1,219,128 = 総出力の 66%）にしか出ない。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":804,"output_tokens":270227,"output_tokens_details":{"thinking_tokens":89291},"cache_read_input_tokens":161790386,"cache_creation_input_tokens":611340},"modelUsage":{"claude-opus-5":{"costUSD":263.7,"inputTokens":2950,"outputTokens":1843731,"cacheReadInputTokens":359336322,"cacheCreationInputTokens":5702466,"thinkingTokens":1219128}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("out:270,227 (thinking:89,291)"), "{clean}");
    assert!(
        clean.contains("total in:365,041,738 out:1,843,731 (thinking:1,219,128, incl. subagents)"),
        "{clean}"
    );
}

#[test]
fn process_result_session_total_omits_thinking_when_absent() {
    // modelUsage に thinkingTokens が無い形式では従来どおりの表記を保つ。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":10,"output_tokens":20},"modelUsage":{"claude-opus-5":{"costUSD":1.0,"inputTokens":100,"outputTokens":200,"cacheReadInputTokens":1000}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("total in:1,100 out:200 (incl. subagents)"),
        "{clean}"
    );
    assert!(!clean.contains("thinking:"), "{clean}");
}

#[test]
fn process_result_session_total_sums_thinking_across_models() {
    // 複数モデルにまたがる思考トークンも合算する。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":10,"output_tokens":20},"modelUsage":{"claude-opus-5":{"costUSD":1.0,"inputTokens":100,"outputTokens":200,"thinkingTokens":150},"claude-haiku-4-5":{"costUSD":0.1,"inputTokens":50,"outputTokens":30,"thinkingTokens":25}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("(thinking:175, incl. subagents)"), "{clean}");
}

#[test]
fn process_result_hides_session_total_without_subagents() {
    // spawned:0 のセッションでは usage と modelUsage が一致するため、総計行は重複ノイズ。
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":0},"usage":{"input_tokens":100,"output_tokens":67798,"cache_read_input_tokens":14640463},"modelUsage":{"claude-opus-5":{"costUSD":1.0,"inputTokens":100,"outputTokens":67798,"cacheReadInputTokens":14640463}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("in:14,640,563 out:67,798"), "{clean}");
    assert!(!clean.contains("incl. subagents"), "{clean}");
}

/// サブエージェントを起動していなくても、Claude Code 内部の呼び出し（圧縮など）の分だけ
/// `modelUsage` が上回る。その分をサブエージェントの消費と書かない。
#[test]
fn session_total_without_subagents_is_labeled_as_internal_calls() {
    let input = r#"{"type":"result","subtype":"success","subagent_stats":{"spawned":0},"usage":{"input_tokens":670,"output_tokens":4466},"modelUsage":{"claude-opus-5-5":{"costUSD":1.0,"inputTokens":670,"outputTokens":4466},"claude-haiku-5-5":{"costUSD":0.004,"inputTokens":38315,"outputTokens":1127}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("total in:38,985 out:5,593 (incl. internal calls)"),
        "{clean}"
    );
    assert!(!clean.contains("incl. subagents"), "{clean}");
}

/// 複数結果では modelUsage が累計、result.usage は結果ごとの値になる。
#[test]
fn later_result_does_not_mistake_earlier_main_tokens_for_subagents() {
    let input = [
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":100,"output_tokens":1000},"modelUsage":{"claude-opus-5":{"costUSD":1.0,"inputTokens":100,"outputTokens":1000}}}"#,
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":20,"output_tokens":200},"modelUsage":{"claude-opus-5":{"costUSD":1.2,"inputTokens":120,"outputTokens":1200}}}"#,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(clean.matches("incl. subagents").count(), 0, "{clean}");
    assert!(clean.contains("in:20 out:200"), "{clean}");
}

#[test]
fn process_result_sums_session_total_across_models() {
    // modelUsage が複数モデルを含む場合も総計を合算する。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":10,"output_tokens":20},"modelUsage":{"claude-opus-5":{"costUSD":1.0,"inputTokens":100,"outputTokens":200,"cacheReadInputTokens":1000},"claude-haiku-4-5":{"costUSD":0.1,"inputTokens":50,"outputTokens":30,"cacheCreationInputTokens":500}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("total in:1,650 out:230"), "{clean}");
}

#[test]
fn process_result_saturates_session_total_on_broken_values() {
    // 壊れた巨大値でも debug build でオーバーフローさせない。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{"a":{"costUSD":1.0,"inputTokens":18446744073709551615,"outputTokens":18446744073709551615,"cacheReadInputTokens":18446744073709551615},"b":{"costUSD":1.0,"inputTokens":10,"outputTokens":10}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("total in:18,446,744,073,709,551,615"),
        "{clean}"
    );
}

#[test]
fn process_result_saturates_total_input_tokens_on_broken_values() {
    // 破損した jsonl で入力側トークンが u64 を超えても panic しない。
    // format-stream はパイプの中段にあり、panic すると claude 本体が SIGPIPE で落ちる。
    let input = r#"{"type":"result","subtype":"success","usage":{"input_tokens":18446744073709551615,"cache_read_input_tokens":1,"cache_creation_input_tokens":1,"output_tokens":5}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(
        clean.contains("in:18,446,744,073,709,551,615 out:5"),
        "{clean}"
    );
}

#[test]
fn format_number_with_commas() {
    assert_eq!(format_number(1234567), "1,234,567");
    assert_eq!(format_number(999), "999");
    assert_eq!(format_number(1000), "1,000");
}

#[test]
fn process_result_without_cache() {
    let input = r#"{"type":"result","total_cost_usd":0.05,"duration_ms":1234,"usage":{"input_tokens":100,"output_tokens":50}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("$0.0500"));
    assert!(clean.contains("in:100 out:50"));
}

#[test]
fn process_result_with_full_stats() {
    // 実際の claude 実行結果と同じく num_turns と cache_creation_input_tokens を含む
    let input = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":41712,"num_turns":9,"total_cost_usd":0.5565,"usage":{"input_tokens":14,"cache_creation_input_tokens":54926,"cache_read_input_tokens":372099,"output_tokens":987}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("$0.5565"), "expected cost in: {}", clean);
    assert!(clean.contains("0m 41s"), "expected duration in: {}", clean);
    assert!(clean.contains("(9 turns)"), "expected turns in: {}", clean);
    // 入力トークン合計: 14 + 54926 + 372099 = 427039
    assert!(
        clean.contains("in:427,039"),
        "expected input tokens with cache creation in: {}",
        clean
    );
    assert!(
        clean.contains("out:987"),
        "expected output tokens in: {}",
        clean
    );
    assert!(
        clean.contains("cache read:372,099 write5m:54,926"),
        "expected cache breakdown in: {}",
        clean
    );
}

#[test]
fn process_result_with_model_usage() {
    // modelUsage のモデル別内訳があっても崩れないことを確認
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.234,"duration_ms":120000,"num_turns":15,"usage":{"input_tokens":500,"cache_read_input_tokens":50000,"output_tokens":2000},"modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":200,"outputTokens":1500,"cacheReadInputTokens":40000,"cost":0.234},"claude-opus-4-6":{"inputTokens":300,"outputTokens":500,"cacheReadInputTokens":10000,"cost":1.0}},"stop_reason":null}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("$1.2340"), "expected cost in: {}", clean);
    assert!(clean.contains("2m 0s"), "expected duration in: {}", clean);
    assert!(clean.contains("(15 turns)"), "expected turns in: {}", clean);
    // 入力トークン合計: 500 + 50000 = 50500
    assert!(
        clean.contains("in:50,500"),
        "expected input tokens in: {}",
        clean
    );
    assert!(
        clean.contains("out:2,000"),
        "expected output tokens in: {}",
        clean
    );
}

#[test]
fn process_result_normalizes_actual_broken_model_suffix() {
    let input = r#"{"type":"result","total_cost_usd":1.0,"duration_ms":1000,"modelUsage":{"claude-opus-5[1m]":{"inputTokens":10,"outputTokens":5,"costUSD":1.0,"canonicalModel":"claude-opus-5"}}}"#;
    let clean = strip_ansi(&run_process(input));

    assert!(clean.contains("claude-opus-5 $1.0000"), "got: {clean}");
    assert!(!clean.contains("[1m]"), "got: {clean}");
}

#[test]
fn process_result_shows_model_and_web_search_usage() {
    let input = [
            r#"{"type":"system","subtype":"init","cwd":"/tmp","session_id":"s1"}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-opus-4-6","id":"msg_1","usage":{"input_tokens":12,"cache_creation_input_tokens":44,"cache_creation":{"ephemeral_5m_input_tokens":30,"ephemeral_1h_input_tokens":14}}}}}"#,
            r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":12,"output_tokens":7,"cache_read_input_tokens":20,"server_tool_use":{"web_search_requests":2}}}}"#,
            r#"{"type":"result","total_cost_usd":0.0101,"duration_ms":1000}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(clean.contains("model claude-opus-4-6"), "got: {}", clean);
    assert!(
        clean.contains("cache read:20 write5m:30 write1h:14"),
        "got: {}",
        clean
    );
    assert!(clean.contains("web search:2"), "got: {}", clean);
}

#[test]
fn process_result_with_stop_reason_null() {
    // team session では stop_reason が null でも処理できる
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.01,"duration_ms":3000,"usage":{"input_tokens":10,"output_tokens":5},"stop_reason":null}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("$0.0100"));
    assert!(clean.contains("0m 3s"));
}

// --- format_diff_lines の単体テスト ---

#[test]
fn process_result_duration_only() {
    // コストなし、duration_ms のみ
    let input =
        r#"{"type":"result","duration_ms":65000,"usage":{"input_tokens":0,"output_tokens":0}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("1m 5s"), "expected duration in: {}", clean);
    // output=0 の場合はトークン行を出力しない
    assert!(
        !clean.contains("in:"),
        "output=0 ではトークン行を出力しない: {}",
        clean
    );
}

#[test]
fn process_result_no_duration() {
    // duration_ms がない場合
    let input =
        r#"{"type":"result","total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":5}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("$0.0100"));
    assert!(!clean.contains("m "), "duration なしでは時間を表示しない");
}

#[test]
fn format_number_zero() {
    assert_eq!(format_number(0), "0");
}

#[test]
fn format_number_large() {
    assert_eq!(format_number(1_000_000), "1,000,000");
}

#[test]
fn format_number_single_digit() {
    assert_eq!(format_number(5), "5");
}

#[test]
fn format_number_three_digits() {
    assert_eq!(format_number(999), "999");
}

#[test]
fn format_number_four_digits() {
    assert_eq!(format_number(1000), "1,000");
}

#[test]
fn process_result_with_web_fetch_requests() {
    let input = [
            r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":10,"output_tokens":5,"server_tool_use":{"web_search_requests":1,"web_fetch_requests":3}}}}"#,
            r#"{"type":"result","total_cost_usd":0.01,"duration_ms":1000}"#,
        ]
        .join("\n");

    let output = run_process(&input);
    let clean = strip_ansi(&output);

    assert!(
        clean.contains("web search:1 fetch:3"),
        "expected web search and fetch in: {}",
        clean
    );
}

#[test]
fn process_result_with_model_usage_breakdown() {
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.5,"duration_ms":60000,"modelUsage":{"claude-opus-4-6[1m]":{"inputTokens":50000,"outputTokens":10000,"costUSD":1.2},"claude-haiku-4-5-20251001":{"inputTokens":5000,"outputTokens":2000,"costUSD":0.3}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("claude-opus-4-6 $1.2000"),
        "正規化したモデル名が表示されるべき: {}",
        clean
    );
    assert!(!clean.contains("[1m]"), "壊れた装飾は除去するべき: {clean}");
    assert!(
        clean.contains("$1.2000"),
        "モデル別コストが表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("claude-haiku"),
        "Haikuモデルも表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_model_usage_cache_and_web() {
    // modelUsage に cacheCreationInputTokens と webSearchRequests が含まれる場合
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":2.0,"duration_ms":120000,"modelUsage":{"claude-opus-4-6[1m]":{"inputTokens":80000,"outputTokens":15000,"costUSD":2.0,"cacheCreationInputTokens":50000,"webSearchRequests":3}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("cache_write:50,000"),
        "キャッシュ書き込みトークンが表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("web:3"),
        "Web検索回数が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_fast_mode_on() {
    // fast_mode_state が "on" の場合は表示される
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.5,"duration_ms":30000,"fast_mode_state":"on"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("fast_mode on"),
        "fast_mode が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_usage_metadata() {
    let input = r#"{"type":"result","subtype":"success","duration_ms":1000,"usage":{"input_tokens":10,"output_tokens":5,"service_tier":"standard","speed":"standard","inference_geo":"us","iterations":[{"type":"message"}]}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("usage tier:standard speed:standard geo:us iterations:1"),
        "got: {clean}"
    );
}

#[test]
fn process_result_with_origin_kind() {
    let input = r#"{"type":"result","subtype":"success","duration_ms":1000,"origin":{"kind":"task-notification"}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("origin task-notification"), "got: {clean}");
}

#[test]
fn process_result_with_fast_mode_off() {
    // fast_mode_state が "off" の場合は表示されない
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.5,"duration_ms":30000,"fast_mode_state":"off"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("fast_mode"),
        "fast_mode off は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_result_with_actual_fast_mode_disabled_reason() {
    let input = r#"{"type":"result","subtype":"success","duration_ms":1000,"fast_mode_state":"off","fast_mode_disabled_reason":"sdk_opt_in_required"}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("fast_mode disabled:sdk_opt_in_required"),
        "fast mode の無効化理由が表示されるべき: {clean}"
    );
}

#[test]
fn process_result_without_fast_mode() {
    // fast_mode_state フィールドがない場合も表示されない
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.5,"duration_ms":30000}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("fast_mode"),
        "fast_mode フィールドがない場合は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_result_model_usage_without_extras() {
    // modelUsage に cacheCreationInputTokens や webSearchRequests がない場合
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.0,"duration_ms":60000,"modelUsage":{"claude-opus-4-6":{"inputTokens":30000,"outputTokens":5000,"costUSD":1.0}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("claude-opus-4-6"),
        "モデル名が表示されるべき: {}",
        clean
    );
    assert!(
        !clean.contains("cache_write"),
        "キャッシュ情報がない場合は表示されるべきでない: {}",
        clean
    );
    assert!(
        !clean.contains("web:"),
        "Web検索情報がない場合は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_result_with_model_usage_cache_read() {
    // modelUsage に cacheReadInputTokens が含まれる場合の表示
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":3.0,"duration_ms":180000,"modelUsage":{"claude-opus-4-6[1m]":{"inputTokens":100,"outputTokens":20000,"costUSD":3.0,"cacheReadInputTokens":5000000,"cacheCreationInputTokens":80000}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("cache_read:5,000,000"),
        "cacheReadInputTokens が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("cache_write:80,000"),
        "cacheCreationInputTokens も表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_duration_api_ms() {
    // duration_api_ms が含まれる場合 api:Xm Ys が表示される
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.0,"duration_ms":600000,"duration_api_ms":900000,"num_turns":50}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("api:15m 0s"),
        "duration_api_ms が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("10m 0s"),
        "duration_ms も表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_ttft_ms() {
    let input = r#"{"type":"result","subtype":"success","duration_ms":600000,"duration_api_ms":900000,"ttft_ms":14837,"num_turns":50}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("ttft:14.8s"), "got: {clean}");
    assert!(clean.contains("api:15m 0s"), "got: {clean}");
}

#[test]
fn process_result_with_stream_latency_fields() {
    // 実 jsonl で確認した ttft_stream_ms（純粋なストリーム遅延）と
    // time_to_request_ms（リクエスト送信までの ms）を表示する。
    let input = r#"{"type":"result","subtype":"success","duration_ms":600000,"ttft_ms":19189,"ttft_stream_ms":3043,"time_to_request_ms":182,"num_turns":50}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("ttft:19.2s"), "got: {clean}");
    assert!(clean.contains("stream:3.0s"), "got: {clean}");
    assert!(clean.contains("req:182ms"), "got: {clean}");
}

#[test]
fn process_result_without_duration_api_ms() {
    // duration_api_ms がない場合は api: が表示されない
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":0.5,"duration_ms":120000,"num_turns":10}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("api:"),
        "duration_api_ms がない場合は api: は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_result_only_1h_cache_no_write5m() {
    // 1hキャッシュのみの場合、write5m が表示されずに write1h のみ表示される
    let lines = [
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-opus-4-6","id":"msg_01","type":"message","role":"assistant","content":[],"stop_reason":null,"usage":{"input_tokens":100,"output_tokens":10,"cache_read_input_tokens":5000,"cache_creation_input_tokens":2000,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":2000}}}}}"#,
        r#"{"type":"result","subtype":"success","total_cost_usd":0.1,"duration_ms":5000}"#,
    ];
    let input = lines.join("\n");
    let output = run_process(&input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("write5m:"),
        "1hのみの場合 write5m は表示されるべきでない: {}",
        clean
    );
    assert!(
        clean.contains("write1h:2,000"),
        "write1h が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_with_context_window_and_max_output() {
    // modelUsage に contextWindow / maxOutputTokens が含まれる場合に併記される
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.5,"duration_ms":60000,"modelUsage":{"claude-opus-4-7[1m]":{"inputTokens":100,"outputTokens":5000,"costUSD":1.5,"contextWindow":1000000,"maxOutputTokens":64000}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("ctx:1M"),
        "contextWindow が単位付きで表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("max_out:64K"),
        "maxOutputTokens が単位付きで表示されるべき: {}",
        clean
    );
}

#[test]
fn process_result_without_context_window_or_max_output() {
    // contextWindow / maxOutputTokens がない場合は表示されない
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.0,"duration_ms":60000,"modelUsage":{"claude-opus-4-6":{"inputTokens":30000,"outputTokens":5000,"costUSD":1.0}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("ctx:"),
        "contextWindow がない場合は表示されるべきでない: {}",
        clean
    );
    assert!(
        !clean.contains("max_out:"),
        "maxOutputTokens がない場合は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_result_context_window_zero_is_hidden() {
    // contextWindow=0 は表示されない (実データ非互換だが防御的に確認)
    let input = r#"{"type":"result","subtype":"success","total_cost_usd":1.0,"duration_ms":60000,"modelUsage":{"claude-opus-4-6":{"inputTokens":10,"outputTokens":5000,"costUSD":1.0,"contextWindow":0,"maxOutputTokens":0}}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("ctx:"),
        "contextWindow=0 は表示されるべきでない: {}",
        clean
    );
    assert!(
        !clean.contains("max_out:"),
        "maxOutputTokens=0 は表示されるべきでない: {}",
        clean
    );
}

/// `is_error:true` のセッションは、失敗の事実と HTTP ステータス・原因本文を出す。
/// 実データでは 47 ドル・30 分を消費したセッションが `subtype:"success"` のまま
/// `is_error:true` / 429 / 支出上限メッセージで終わっており、フッターに出ていたのは
/// `terminal api_error` の 1 行だけだった。
#[test]
fn result_error_shows_status_and_message() {
    let input = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"terminal_reason":"api_error","result":"You've hit your individual spend limit · run /usage-credits to raise it","total_cost_usd":47.1158}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("error (HTTP 429)"), "{clean}");
    assert!(
        clean.contains("You've hit your individual spend limit"),
        "{clean}"
    );
}

/// HTTP ステータスを伴わない失敗でも、失敗の事実と本文は出す。
#[test]
fn result_error_without_status_still_shows_message() {
    let input = r#"{"type":"result","is_error":true,"result":"Execution cancelled by the user"}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("error: Execution cancelled by the user"),
        "{clean}"
    );
    assert!(!clean.contains("HTTP"), "{clean}");
}

#[test]
fn result_startup_failure_shows_errors_without_result_text() {
    let input = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"errors":["No conversation found with session ID: missing-session","","Additional context\nfor recovery"]}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("error: No conversation found with session ID"),
        "{clean}"
    );
    let error_line = clean.lines().find(|line| line.contains("error:")).unwrap();
    assert!(
        error_line.contains("; Additional context for recovery"),
        "{clean}"
    );
}

#[test]
fn result_startup_errors_do_not_replace_explicit_result_text() {
    let input = r#"{"type":"result","is_error":true,"result":"Primary failure","errors":["Secondary failure"]}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("error: Primary failure"), "{clean}");
    assert!(!clean.contains("Secondary failure"), "{clean}");
}

/// 成功セッションの `result` は最終テキストとして既にストリーム済みなので出さない。
#[test]
fn result_success_does_not_repeat_the_final_text() {
    let input = r#"{"type":"result","is_error":false,"result":"done","total_cost_usd":0.5}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(!clean.contains("error"), "{clean}");
    assert!(!clean.contains("done"), "{clean}");
}

/// サブエージェントの種別内訳。`codex` が 2 体なのか `Explore` が 5 体なのかで
/// コストの意味が全く違うため、件数だけの `spawned:12` では読み取れない。
#[test]
fn subagent_summary_lists_the_type_breakdown() {
    let input = r#"{"type":"result","subagent_stats":{"spawned":12,"completed":12,"by_type":{"general-purpose":4,"Explore":5,"security-engineer":1,"codex":2}}}"#;
    let clean = strip_ansi(&run_process(input));
    // 多い順（同数は名前順）で安定させる。
    assert!(
        clean.contains("[Explore:5 general-purpose:4 codex:2 security-engineer:1]"),
        "{clean}"
    );
}

/// `by_type` が無い / 空の形式では従来どおり件数だけを出す。
#[test]
fn subagent_summary_without_type_breakdown_keeps_the_short_form() {
    let input = r#"{"type":"result","subagent_stats":{"spawned":2,"completed":2,"by_type":{}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("subagents spawned:2 completed:2 failed:0"),
        "{clean}"
    );
    assert!(!clean.contains('['), "{clean}");
}

// --- 再開（`--resume`）したセッション: `model_usage_since_last_result` による「この実行」の集計 ---
// `total_cost_usd` / `modelUsage` / `duration_api_ms` はセッションの累計で、中断前の
// プロセスの消費を含む。`model_usage_since_last_result` はこのプロセスの分。

/// 実データ（再開した 14 ターン・サブエージェント無し）の形。中断前の出力 448,091 トークンを
/// サブエージェントの消費に見せず、この実行のコストを主に、累計を補足に出す。
const RESUMED_RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":131300,"duration_api_ms":4478720,"num_turns":14,"total_cost_usd":40.2602262,"usage":{"input_tokens":670,"cache_creation_input_tokens":613039,"cache_read_input_tokens":7396753,"output_tokens":11232,"output_tokens_details":{"thinking_tokens":7088}},"modelUsage":{"claude-opus-5-5":{"inputTokens":670,"outputTokens":459323,"cacheReadInputTokens":94326301,"cacheCreationInputTokens":1727737,"webSearchRequests":0,"costUSD":40.2602262,"contextWindow":1000000,"maxOutputTokens":128000,"thinkingTokens":294231}},"model_usage_since_last_result":{"claude-opus-5-5":{"inputTokens":670,"outputTokens":11232,"cacheReadInputTokens":7396753,"cacheCreationInputTokens":613039,"webSearchRequests":0,"costUSD":6.6085354,"contextWindow":1000000,"maxOutputTokens":128000,"thinkingTokens":7088}}}"#;

#[test]
fn resumed_session_footer_reports_this_run_and_session_totals_separately() {
    let clean = strip_ansi(&run_process(RESUMED_RESULT));
    assert!(clean.contains("💰 $6.6085 (session $40.2602)"), "{clean}");
    assert!(clean.contains("session-api:74m 38s"), "{clean}");
    assert!(!clean.contains(" api:74m"), "{clean}");
    assert!(
        !clean.contains("incl. subagents"),
        "中断前の消費をサブエージェントの分として出さない: {clean}"
    );
    assert!(
        clean.contains("claude-opus-5-5 $6.6085 (in:670 out:11,232 cache_read:7,396,753 cache_write:613,039 ctx:1M max_out:128K)"),
        "{clean}"
    );
    assert!(!clean.contains("459,323"), "{clean}");
}

/// 再開していないセッション（since と modelUsage が一致）は従来と同じ表示になる。
#[test]
fn fresh_session_footer_is_unchanged_when_run_equals_session() {
    let input = r#"{"type":"result","duration_ms":60000,"duration_api_ms":50000,"num_turns":3,"total_cost_usd":1.5,"usage":{"input_tokens":100,"output_tokens":50},"modelUsage":{"m":{"inputTokens":100,"outputTokens":900,"costUSD":1.5}},"model_usage_since_last_result":{"m":{"inputTokens":100,"outputTokens":900,"costUSD":1.5}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("💰 $1.5000\n"), "{clean}");
    assert!(clean.contains(" api:0m 50s"), "{clean}");
    assert!(!clean.contains("session"), "{clean}");
    // サブエージェントの消費（modelUsage 側の出力が多い）は従来どおり総計に出す。
    assert!(
        clean.contains("total in:100 out:900 (incl. subagents)"),
        "{clean}"
    );
    assert!(clean.contains("m $1.5000 (in:100 out:900)"), "{clean}");
}

/// メインループの応答 1 件分のストリーム（使用量を持つイベントだけ）。
fn streamed_response(id: &str, input_tokens: u64, output_tokens: u64) -> String {
    [
        format!(
            r#"{{"type":"stream_event","event":{{"type":"message_start","message":{{"id":"{id}","model":"m","usage":{{"input_tokens":{input_tokens},"output_tokens":1}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"stream_event","event":{{"type":"message_delta","delta":{{"stop_reason":"end_turn"}},"usage":{{"input_tokens":{input_tokens},"output_tokens":{output_tokens}}}}}}}"#
        ),
        r#"{"type":"stream_event","event":{"type":"message_stop"}}"#.to_string(),
    ]
    .join("\n")
}

/// 前の `result` の後に応答が届いたのに `model_usage_since_last_result` が `{}` なら、モデル別の
/// 報告が欠けている。そのターン数を伝え、値が少なく出ていると分かるようにする。
#[test]
fn unreported_model_usage_is_called_out_as_an_undercount() {
    let first = r#"{"type":"result","num_turns":10,"total_cost_usd":2.0,"usage":{"input_tokens":100,"output_tokens":50},"modelUsage":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}},"model_usage_since_last_result":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}}}"#;
    let second = r#"{"type":"result","num_turns":14,"total_cost_usd":2.0,"usage":{"input_tokens":30,"output_tokens":11048},"modelUsage":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}},"model_usage_since_last_result":{}}"#;
    let response = streamed_response("msg_2", 30, 11048);
    let clean = strip_ansi(&run_process(&[first, &response, second].join("\n")));
    let notes: Vec<_> = clean
        .lines()
        .filter(|line| line.contains("model usage not reported"))
        .collect();
    assert_eq!(
        notes,
        ["   model usage not reported for 14 turns (cost and model totals undercount)"],
        "{clean}"
    );
}

/// 背景のタスクを待って保留された `result` は、まとめて書かれる（実データでは 5 件が 3 ミリ秒の
/// うちに続いた）。全ターンの消費は最初の 1 件に入り、続く `result` の
/// `model_usage_since_last_result` は `{}` になる。消費は集計に入っているので、漏れがあるとも、
/// サブエージェントが消費したとも書かない。
#[test]
fn results_released_together_are_neither_undercounted_nor_blamed_on_subagents() {
    let model_usage = r#"{"m":{"inputTokens":130,"outputTokens":1050,"costUSD":2.0}}"#;
    let first = format!(
        r#"{{"type":"result","num_turns":10,"total_cost_usd":2.0,"subagent_stats":{{"spawned":0}},"usage":{{"input_tokens":100,"output_tokens":50}},"modelUsage":{model_usage},"model_usage_since_last_result":{model_usage}}}"#
    );
    let second = format!(
        r#"{{"type":"result","num_turns":14,"total_cost_usd":2.0,"subagent_stats":{{"spawned":0}},"usage":{{"input_tokens":30,"output_tokens":1000}},"modelUsage":{model_usage},"model_usage_since_last_result":{{}}}}"#
    );
    let input = [
        streamed_response("msg_1", 100, 50),
        streamed_response("msg_2", 30, 1000),
        first,
        second,
    ]
    .join("\n");
    let clean = strip_ansi(&run_process(&input));
    assert_eq!(clean.matches("💰 $2.0000\n").count(), 2, "{clean}");
    assert!(!clean.contains("not reported"), "{clean}");
    assert!(!clean.contains("total in:"), "{clean}");
}

/// 応答ごとの使用量は、`message_delta` が複数回届いても 1 応答につき 1 回だけ数える。
#[test]
fn streamed_usage_counts_each_response_once() {
    let delta = r#"{"type":"stream_event","event":{"type":"message_delta","delta":{},"usage":{"output_tokens":40}}}"#;
    let result = r#"{"type":"result","total_cost_usd":1.0,"usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{"m":{"inputTokens":200,"outputTokens":100,"costUSD":1.0}}}"#;
    let input = [
        &streamed_response("msg_1", 100, 50),
        delta,
        &streamed_response("msg_2", 100, 50),
        result,
    ]
    .join("\n");
    // メインは入力 200・出力 90（40 + 50）。モデル別の合計（100）との差 10 は、メイン以外の消費。
    let clean = strip_ansi(&run_process(&input));
    assert!(clean.contains("total in:200 out:100"), "{clean}");
}

/// 何もしなかった通知のターン（usage 0・since `{}`）は、欠けたものとして数えない。
#[test]
fn idle_result_with_empty_model_usage_is_not_an_undercount() {
    let first = r#"{"type":"result","num_turns":10,"total_cost_usd":2.0,"usage":{"input_tokens":100,"output_tokens":50},"modelUsage":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}},"model_usage_since_last_result":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}}}"#;
    let idle = r#"{"type":"result","num_turns":0,"total_cost_usd":2.0,"usage":{"input_tokens":0,"output_tokens":0},"modelUsage":{"m":{"inputTokens":100,"outputTokens":50,"costUSD":2.0}},"model_usage_since_last_result":{}}"#;
    let clean = strip_ansi(&run_process(&[first, idle].join("\n")));
    assert!(!clean.contains("not reported"), "{clean}");
    assert_eq!(clean.matches("💰 $2.0000\n").count(), 2, "{clean}");
}

/// 再開した直後に 1 ターンも消費せずに終わった（since が `{}`）なら、この実行のコストは 0。
#[test]
fn resumed_run_without_consumption_reports_zero_for_this_run() {
    let input = r#"{"type":"result","num_turns":1,"duration_api_ms":4368670,"total_cost_usd":33.6516908,"usage":{"input_tokens":0,"output_tokens":0},"modelUsage":{"m":{"inputTokens":10,"outputTokens":448091,"costUSD":33.6516908}},"model_usage_since_last_result":{}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("💰 $0.0000 (session $33.6517)"), "{clean}");
    assert!(!clean.contains("448,091"), "{clean}");
}

/// `model_usage_since_last_result` を持たない旧形式は、従来どおり `modelUsage` を出す。
#[test]
fn footer_without_since_field_keeps_the_session_values() {
    let input = r#"{"type":"result","duration_ms":1000,"duration_api_ms":4478720,"total_cost_usd":40.26,"usage":{"input_tokens":10,"output_tokens":5},"modelUsage":{"m":{"inputTokens":10,"outputTokens":500,"costUSD":40.26}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("💰 $40.2600\n"), "{clean}");
    assert!(clean.contains("(api:74m 38s)"), "{clean}");
    assert!(!clean.contains("session"), "{clean}");
    assert!(clean.contains("m $40.2600 (in:10 out:500)"), "{clean}");
    assert!(!clean.contains("not reported"), "{clean}");
}

/// 同じ実行の中で `model_usage_since_last_result` を足し合わせる（セッションの値は足さない）。
#[test]
fn run_model_usage_is_summed_across_results() {
    let first = r#"{"type":"result","total_cost_usd":11.0,"usage":{"input_tokens":1,"output_tokens":100},"modelUsage":{"m":{"inputTokens":11,"outputTokens":1100,"costUSD":11.0}},"model_usage_since_last_result":{"m":{"inputTokens":1,"outputTokens":100,"costUSD":1.0}}}"#;
    let second = r#"{"type":"result","total_cost_usd":12.0,"usage":{"input_tokens":1,"output_tokens":100},"modelUsage":{"m":{"inputTokens":12,"outputTokens":1200,"costUSD":12.0}},"model_usage_since_last_result":{"m":{"inputTokens":1,"outputTokens":100,"costUSD":1.0}}}"#;
    let clean = strip_ansi(&run_process(&[first, second].join("\n")));
    assert!(clean.contains("💰 $1.0000 (session $11.0000)"), "{clean}");
    assert!(clean.contains("💰 $2.0000 (session $12.0000)"), "{clean}");
    assert!(clean.contains("m $2.0000 (in:2 out:200)"), "{clean}");
}

/// 枠の大きさ（contextWindow / maxOutputTokens）がモデル別の報告に無ければ、セッション側から補う。
#[test]
fn run_model_usage_takes_window_sizes_from_the_session_entry() {
    let input = r#"{"type":"result","total_cost_usd":1.0,"usage":{"input_tokens":1,"output_tokens":10},"modelUsage":{"m":{"inputTokens":1,"outputTokens":10,"costUSD":1.0,"contextWindow":200000,"maxOutputTokens":64000}},"model_usage_since_last_result":{"m":{"inputTokens":1,"outputTokens":10,"costUSD":1.0}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("ctx:200K max_out:64K"), "{clean}");
}

/// 壊れた値（負のコスト・型違いのエントリ・巨大値）でも panic せず、足せる値だけを足す。
#[test]
fn run_model_usage_tolerates_broken_entries() {
    let input = r#"{"type":"result","total_cost_usd":1.0,"usage":{"input_tokens":1,"output_tokens":10},"modelUsage":{"m":{"inputTokens":1,"outputTokens":10,"costUSD":1.0}},"model_usage_since_last_result":{"m":{"inputTokens":18446744073709551615,"outputTokens":18446744073709551615,"cacheReadInputTokens":18446744073709551615,"costUSD":-5.0},"x":"broken"}}"#;
    let clean = strip_ansi(&run_process(&[input, input].join("\n")));
    assert!(clean.contains("💰 $1.0000"), "{clean}");
    assert!(clean.contains("18,446,744,073,709,551,615"), "{clean}");
}

#[test]
fn tool_call_refusals_are_distinct_from_permission_denials() {
    let input = r#"{"type":"result","subtype":"success","tool_calls":{"refused":{"read_only":0,"sent":0,"may_change":3},"not_refused":{"read_only":279,"sent":0,"may_change":497}},"permission_denials":[{"tool_name":"Read"}]}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("⚠  tool calls refused:3 not-refused:776"),
        "{clean}"
    );
    assert!(clean.contains("permission_denials 1 (Read)"), "{clean}");
}

#[test]
fn tool_call_counts_ignore_invalid_data_and_saturate() {
    for calls in [
        "null",
        "[]",
        r#"{"refused":{"total":7,"sent":-1,"read_only":"3"}}"#,
        r#"{"not_refused":{"sent":0}}"#,
    ] {
        let input = format!(r#"{{"type":"result","tool_calls":{calls}}}"#);
        assert!(!run_process(&input).contains("tool calls"));
    }
    let input = r#"{"type":"result","tool_calls":{"not_refused":{"read_only":18446744073709551615,"sent":1,"total":4}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("tool calls not-refused:18,446,744,073,709,551,615"),
        "{clean}"
    );
    assert!(!clean.contains("⚠") && !clean.contains(" refused:"));
}
