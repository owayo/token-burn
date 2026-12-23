//! レート制限イベント表示・stop file 作成・時刻整形のテスト。

use super::*;

#[test]
fn process_rate_limit_event_ignored() {
    // rate_limit_event は無視される
    let input = r#"{"type":"rate_limit_event","limits":{"input_tokens":{"limit":100000,"remaining":50000}}}"#;
    let output = run_process(input);
    assert!(output.is_empty(), "rate_limit_event は出力されるべきでない");
}

#[test]
fn process_rate_limit_warning_shows_utilization() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.79}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("79%"), "使用率が表示されるべき: {}", clean);
    assert!(
        clean.contains("seven_day"),
        "制限タイプが表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_rejected_shows_error() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("rejected"),
        "拒否状態が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("five_hour"),
        "制限タイプが表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_allowed_is_silent() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","utilization":0.5}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.is_empty(),
        "allowed は表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_rate_limit_allowed_with_details_is_shown() {
    // 実データにある overage 情報付き allowed は補足情報を表示する
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","resetsAt":1776009600,"overageStatus":"rejected","overageResetsAt":1776006000,"overageDisabledReason":"org_level_disabled_until","isUsingOverage":false}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("allowed"),
        "allowed 状態が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("five_hour"),
        "制限タイプが表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("overage:rejected"),
        "overage 状態が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("overage_resets"),
        "overage のリセット時刻が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("resets"),
        "リセット時刻が表示されるべき: {}",
        clean
    );
}

#[test]
fn allowed_details_keep_the_overage_reset_time_intact() {
    // 実データの `five_hour` + overage 一式は 85 文字で、枠名まで同じ切り詰め予算へ
    // 入れると末尾の `overage_resets:` が `10/...` の形で消える（実ログの整形結果で
    // 41 件、overage 付き allowed 行の全件）。復旧が数週間先であることを示す唯一の
    // 手掛かりなので、切り詰めの犠牲にしてはいけない。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","resetsAt":1776009600,"overageStatus":"rejected","overageResetsAt":1777000000,"overageDisabledReason":"org_level_disabled_until","isUsingOverage":false}}"#;
    let clean = strip_ansi(&run_process(input));

    let expected = chrono::DateTime::from_timestamp(1_777_000_000, 0)
        .expect("固定値のタイムスタンプは常に変換できる")
        .with_timezone(&chrono::Local)
        .format("%m/%d %H:%M")
        .to_string();
    assert!(
        clean.contains(&format!("overage_resets:{expected}")),
        "overage のリセット日時が切り詰められずに出るべき (期待: {expected}): {clean}"
    );
    assert!(
        !clean.contains("..."),
        "補足が切り詰められるべきでない: {clean}"
    );
    assert!(clean.contains("five_hour"), "枠名も残るべき: {clean}");
}

/// 警告が出る前でも、枠をどこまで使っているかを同じ行に出す（実データでは週次枠の 72%）。
#[test]
fn allowed_row_shows_the_utilization_of_each_window() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","resetsAt":1776009600,"unifiedWindows":{"five_hour":{"utilization":0.13,"resetsAt":1776009600},"seven_day":{"utilization":0.72,"resetsAt":1776400000}}}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.contains("allowed (five_hour) [5h 13% / 7d 72%] resets "),
        "{clean}"
    );
}

/// 使用率しか無いイベントは高頻度に届き得るので、それだけを理由に行を増やさない。
#[test]
fn allowed_utilization_alone_does_not_add_a_row() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","unifiedWindows":{"seven_day":{"utilization":0.72}}}}"#;
    assert_eq!(run_process(input), "");
}

/// チームで共有する予算を使い切った拒否は、本人の上限に達したのと区別する。長い補足が
/// 重なっても、末尾の復旧日時は切り詰めない。
#[test]
fn rejected_row_names_the_limit_scope_without_losing_the_reset_time() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"overage","overageStatus":"allowed_warning","isUsingOverage":true,"overageDisabledReason":"seat_tier_zero_credit_limit","limitScope":"group_pool","overageResetsAt":1777000000}}"#;
    let clean = strip_ansi(&run_process(input));
    let expected = chrono::DateTime::from_timestamp(1_777_000_000, 0)
        .expect("固定値のタイムスタンプは常に変換できる")
        .with_timezone(&chrono::Local)
        .format("%m/%d %H:%M")
        .to_string();
    assert!(
        clean.contains(&format!(
            "(overage:allowed_warning using_overage reason:seat_tier_zero_credit_limit scope:group_pool overage_resets:{expected})"
        )),
        "{clean}"
    );
}

#[test]
fn process_rate_limit_event_breaks_open_text_line() {
    // 実ログではテキスト delta の単語途中に rate_limit_event が到着する。通知を直接
    // 書くと `I<通知>'ll` のように本文と同じ行へ混入するため、独立した行へ分離する。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"I"}}}"#,
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","resetsAt":1776009600}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"'ll continue"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    let clean = strip_ansi(&run_process(&input));
    assert!(
        clean.contains("I\n  ℹ Rate limit status: allowed (five_hour)"),
        "rate-limit 通知は本文と独立した行へ出るべき: {clean:?}"
    );
    assert!(
        clean.contains("\n'll continue\n"),
        "通知後の text delta も独立した本文行へ続くべき: {clean:?}"
    );
}

#[test]
fn process_silent_rate_limit_event_keeps_open_text_line() {
    // 詳細の無い allowed は表示しないため、前後の本文 delta に改行を挟まない。
    let input = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"前半"}}}"#,
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour"}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"後半"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
    ]
    .join("\n");

    assert_eq!(strip_ansi(&run_process(&input)), "前半後半\n");
}

#[test]
fn process_rate_limit_auto_stop_touches_stop_file() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 95% >= threshold 95 → stop file が作成される
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.95}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("auto-stop"),
        "auto-stop メッセージが表示されるべき: {}",
        clean
    );
    assert!(clean.contains("95%"), "使用率が表示されるべき: {}", clean);
    assert!(stop_file.exists(), "stop file が作成されるべき");
}

#[test]
fn process_rate_limit_below_threshold_no_stop_file() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 79% < threshold 95 → 通常の警告、stop file は作成されない
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.79}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("79%"),
        "通常の警告が表示されるべき: {}",
        clean
    );
    assert!(
        !clean.contains("Rate limit auto-stop"),
        "auto-stop は表示されるべきでない: {}",
        clean
    );
    assert!(!stop_file.exists(), "stop file は作成されるべきでない");
}

#[test]
fn process_rate_limit_rejected_touches_stop_file() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("rejected"),
        "拒否メッセージが表示されるべき: {}",
        clean
    );
    assert!(
        stop_file.exists(),
        "rejected 時に stop file が作成されるべき"
    );
}

/// `rateLimitType` は表示と停止ファイルの両方に入る。制御文字や長すぎる値をそのまま書かない。
#[test]
fn a_malformed_limit_type_cannot_break_the_output_or_the_stop_file() {
    for status in ["rejected", "allowed_warning", "allowed"] {
        for name in [
            "seven\x1b[2J_day\x1b]0;evil".to_string(),
            "seven_day\n".to_string() + &"x".repeat(5_000),
        ] {
            let tmp = tempfile::TempDir::new().unwrap();
            let stop_file = tmp.path().join("stop");
            let input = serde_json::json!({"type": "rate_limit_event", "rate_limit_info": {
                "status": status,
                "rateLimitType": name,
                "utilization": 0.97,
                "resetsAt": 1776009600,
                "overageStatus": "allowed",
                "isUsingOverage": true,
            }});
            let output = run_process_with_opts(&input.to_string(), None, Some(&stop_file), 95);
            let clean = strip_ansi(&output);
            assert!(clean.contains("seven_day"), "{status}: {clean:?}");
            assert!(!clean.contains("evil"), "{status}: {clean:?}");
            assert_eq!(clean.trim_end().lines().count(), 1, "{status}: {clean:?}");
            assert!(clean.chars().count() < 300, "{status}: {clean:?}");
            assert!(
                !clean.trim_end().chars().any(char::is_control),
                "{status}: {clean:?}"
            );
            if status != "allowed" {
                let reason = std::fs::read_to_string(&stop_file).unwrap();
                assert!(reason.contains("seven_day"), "{status}: {reason:?}");
                assert!(
                    !reason.trim_end().chars().any(char::is_control),
                    "{status}: {reason:?}"
                );
                assert!(reason.chars().count() < 300, "{status}: {reason:?}");
            }
        }
    }
}

#[test]
fn process_rate_limit_custom_threshold() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 80% が閾値 80% 以上なので自動停止する
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.80}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 80);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("auto-stop"),
        "カスタム閾値で auto-stop されるべき: {}",
        clean
    );
    assert!(clean.contains("80%"), "閾値が表示されるべき: {}", clean);
    assert!(stop_file.exists(), "stop file が作成されるべき");
}

#[test]
fn process_rate_limit_no_stop_file_path_still_shows_message() {
    // stop_file が None でも閾値超過時のメッセージは表示される
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.96}}"#;
    let output = run_process_with_opts(input, None, None, 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("auto-stop"),
        "stop_file なしでも auto-stop メッセージは表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_stop_file_is_idempotent_and_preserves_existing_content() {
    // 既存の stop_file が存在する場合、`create_new` により上書きされず内容を保持する。
    // 別ワーカーが先に書き込んだ理由を後続イベントが消してしまうのを防ぐため。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let existing = "preexisting reason\n";
    std::fs::write(&stop_file, existing).unwrap();

    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}"#;
    let _ = run_process_with_opts(input, None, Some(&stop_file), 95);

    let after = std::fs::read_to_string(&stop_file).unwrap();
    assert_eq!(
        after, existing,
        "既存の stop file 内容は維持されるべき (create_new で上書きしない)"
    );
}

#[test]
fn process_rate_limit_stop_file_creation_failure_is_surfaced() {
    // stop file の親ディレクトリが存在しない等で作成に失敗した場合、握り潰さずに
    // 警告を出力へ明示する。後続タスクの自動停止シグナル（stop file）が生成されない
    // ことを可視化するため（format-stream はパイプ中段で exit code が観測されない）。
    let tmp = tempfile::TempDir::new().unwrap();
    // 存在しないサブディレクトリ配下を指定 → create_new が NotFound で失敗する。
    let stop_file = tmp.path().join("missing-dir").join("stop");
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"weekly"}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("rejected"),
        "拒否メッセージは表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("作成に失敗"),
        "stop file 作成失敗の警告が表示されるべき: {}",
        clean
    );
    assert!(
        !stop_file.exists(),
        "作成に失敗したので stop file は存在しない"
    );
}

#[test]
fn process_rate_limit_warning_shows_resets_at() {
    // resetsAt タイムスタンプがローカル時刻で表示される
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.80,"resetsAt":1776009600}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("80%"), "使用率が表示されるべき: {}", clean);
    assert!(
        clean.contains("resets"),
        "リセット時刻が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_rejected_shows_resets_at() {
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":1776009600}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("rejected"),
        "拒否状態が表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("resets"),
        "リセット時刻が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_without_resets_at() {
    // resetsAt がない場合はリセット時刻を表示しない
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.79}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("79%"), "使用率が表示されるべき: {}", clean);
    assert!(
        !clean.contains("resets"),
        "resetsAt がない場合はリセット時刻が表示されるべきでない: {}",
        clean
    );
}

#[test]
fn process_rate_limit_warning_shows_surpassed_threshold() {
    // surpassedThreshold (0.9) が含まれる場合は警告閾値が併記される
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.91,"surpassedThreshold":0.9}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(clean.contains("91%"), "使用率が表示されるべき: {}", clean);
    assert!(
        clean.contains("warning at 90%"),
        "通過済み警告閾値が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_auto_stop_shows_surpassed_threshold() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.96,"surpassedThreshold":0.95}}"#;
    let output = run_process_with_opts(input, None, Some(&stop_file), 95);
    let clean = strip_ansi(&output);
    assert!(
        clean.contains("auto-stop"),
        "auto-stop メッセージが表示されるべき: {}",
        clean
    );
    assert!(
        clean.contains("warning at 95%"),
        "auto-stop 時も通過済み警告閾値が表示されるべき: {}",
        clean
    );
}

#[test]
fn process_rate_limit_warning_without_surpassed_threshold() {
    // surpassedThreshold がない場合は併記されない
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.80}}"#;
    let output = run_process(input);
    let clean = strip_ansi(&output);
    assert!(
        !clean.contains("warning at"),
        "surpassedThreshold がない場合は表示されるべきでない: {}",
        clean
    );
}

// --- format_token_size の単体テスト ---

#[test]
fn format_token_size_million() {
    assert_eq!(format_token_size(1_000_000), "1M");
    assert_eq!(format_token_size(2_000_000), "2M");
}

#[test]
fn format_token_size_thousands() {
    assert_eq!(format_token_size(64_000), "64K");
    assert_eq!(format_token_size(200_000), "200K");
}

#[test]
fn format_token_size_non_round_falls_back_to_number() {
    // ちょうど割り切れない値はカンマ区切りの数値表示にフォールバック
    assert_eq!(format_token_size(64_500), "64,500");
    assert_eq!(format_token_size(1_500_500), "1,500,500");
}

#[test]
fn format_token_size_small_value() {
    assert_eq!(format_token_size(500), "500");
    assert_eq!(format_token_size(0), "0");
}

#[test]
fn format_token_size_exactly_one_thousand_is_k() {
    // ちょうど 1000 は K 表記の下限境界
    assert_eq!(format_token_size(1_000), "1K");
    // 999 は K 未満なので数値表示
    assert_eq!(format_token_size(999), "999");
}

#[test]
fn format_token_size_million_takes_precedence_over_thousand() {
    // 1_000_000 は 1000 の倍数でもあるが、M 判定が先なので "1000K" ではなく "1M"
    assert_eq!(format_token_size(1_000_000), "1M");
}

#[test]
fn format_token_size_thousand_multiple_above_million_uses_k() {
    // 1_001_000 は 1M の倍数ではないが 1000 の倍数なので K 表記（"1001K"）
    assert_eq!(format_token_size(1_001_000), "1001K");
}

#[test]
fn format_token_size_near_million_non_multiples_fall_back_to_number() {
    // 100 万近傍で割り切れない値は数値表示にフォールバック
    assert_eq!(format_token_size(999_999), "999,999");
    assert_eq!(format_token_size(1_000_001), "1,000,001");
}

// --- format_resets_at の単体テスト ---

#[test]
fn format_resets_at_valid_timestamp() {
    let info: serde_json::Value = serde_json::from_str(r#"{"resetsAt":1776009600}"#).unwrap();
    let result = format_resets_at(&info);
    assert!(
        result.starts_with(" resets "),
        "有効なタイムスタンプはリセット時刻を返すべき: {}",
        result
    );
}

#[test]
fn format_resets_at_missing_field() {
    let info: serde_json::Value = serde_json::from_str(r#"{"status":"allowed"}"#).unwrap();
    let result = format_resets_at(&info);
    assert_eq!(result, "", "resetsAt がない場合は空文字列を返すべき");
}

#[test]
fn format_resets_at_null_value() {
    let info: serde_json::Value = serde_json::from_str(r#"{"resetsAt":null}"#).unwrap();
    let result = format_resets_at(&info);
    assert_eq!(result, "", "resetsAt が null の場合は空文字列を返すべき");
}

// --- overage（超過枠）補足と日付付きリセット時刻のテスト ---
// いずれも ~/Documents/token-burn の実 jsonl に現れた rate_limit_info を再現する。

#[test]
fn rejected_shows_overage_details() {
    // 実データの rejected は overageStatus / overageResetsAt / isUsingOverage を伴う。
    // これらを落とすと 5 時間枠の resets だけが残り、実際は超過枠まで使い切っていて
    // 復旧が数週間先でも「その時刻まで待てば再開できる」と誤読される。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1785772200,"rateLimitType":"five_hour","overageStatus":"allowed","overageResetsAt":1788220800,"isUsingOverage":true,"overageInUse":true}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("rejected"), "{clean}");
    assert!(clean.contains("five_hour"), "{clean}");
    assert!(
        clean.contains("overage:allowed"),
        "overage の可否が表示されるべき: {clean}"
    );
    assert!(
        clean.contains("using_overage"),
        "超過枠を消費中である旨が表示されるべき: {clean}"
    );
    assert!(
        clean.contains("overage_resets:"),
        "超過枠のリセット時刻が表示されるべき: {clean}"
    );
}

#[test]
fn rejected_without_overage_keeps_previous_format() {
    // overage 情報が無い rejected は従来どおり括弧を増やさない。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(
        clean.trim_end().ends_with("rejected (five_hour)"),
        "余計な括弧を付けないべき: {clean}"
    );
}

#[test]
fn warning_shows_using_overage() {
    // 警告イベントは実データで isUsingOverage を常に持つ。通常枠の警告か
    // 超過枠の警告かを区別できないと停止判断を誤る。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.79,"isUsingOverage":true}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("79%"), "{clean}");
    assert!(
        clean.contains("using_overage"),
        "超過枠の消費中表示が必要: {clean}"
    );
}

#[test]
fn warning_without_overage_has_no_overage_suffix() {
    // isUsingOverage:false のときは補足を付けない（過剰表示の防止）。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.79,"isUsingOverage":false}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(!clean.contains("using_overage"), "{clean}");
}

#[test]
fn overage_in_use_alias_is_recognized() {
    // isUsingOverage が無く overageInUse だけの形でも超過枠消費として扱う。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","overageInUse":true}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("using_overage"), "{clean}");
}

#[test]
fn auto_stop_line_includes_overage_flag() {
    // 閾値超過で停止する行にも超過枠の消費有無を残す。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.96,"surpassedThreshold":0.95,"isUsingOverage":true}}"#;
    let clean = strip_ansi(&run_process(input));
    assert!(clean.contains("auto-stop"), "{clean}");
    assert!(clean.contains("using_overage"), "{clean}");
}

// --- 停止判定の基準枠（unifiedWindows）のテスト ---
// 実データ（~/Documents/token-burn の jsonl）では、月次の追加課金枠が 103% に
// なると `rateLimitType:"overage"` / `utilization:1.03` の警告が繰り返し届く
// （13 セッションで 188 件）。同じイベントの `unifiedWindows.five_hour` は 0.13 で
// リクエストは通っており、この % で全タスクを止めてはいけない。

#[test]
fn overage_warning_does_not_stop_when_gating_windows_are_low() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 実ログそのままの overage 警告。5 時間枠 13% / 7 日枠 54% で余裕がある。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"overage","utilization":1.03,"isUsingOverage":false,"surpassedThreshold":1,"unifiedWindows":{"five_hour":{"utilization":0.13},"seven_day":{"utilization":0.54},"seven_day_overage_included":{"utilization":0.02}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(
        !clean.contains("Rate limit auto-stop"),
        "追加課金枠の使用率で停止してはいけない: {clean}"
    );
    assert!(
        !stop_file.exists(),
        "5 時間枠 13% で stop file が作られてはいけない"
    );
    assert!(clean.contains("103%"), "警告自体は表示する: {clean}");
    assert!(
        clean.contains("no auto-stop"),
        "停止判定に使わない枠であることを明示すべき: {clean}"
    );
    assert!(
        clean.contains("5h 13%") && clean.contains("7d 54%"),
        "実際に判定へ使う枠の使用率を併記すべき: {clean}"
    );
}

#[test]
fn overage_warning_still_stops_when_five_hour_is_exhausted() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // overage の警告でも、同じイベントの 5 時間枠が閾値を超えていれば停止する。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"overage","utilization":1.03,"surpassedThreshold":1,"unifiedWindows":{"five_hour":{"utilization":0.95},"seven_day":{"utilization":0.54}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(clean.contains("auto-stop"), "{clean}");
    assert!(
        clean.contains("95% used (five_hour)"),
        "停止理由は追加課金枠でなく 5 時間枠であるべき: {clean}"
    );
    assert!(
        !clean.contains("warning at"),
        "追加課金枠に対する警告閾値を 5 時間枠の停止行へ持ち込まない: {clean}"
    );
    assert!(stop_file.exists(), "stop file が作成されるべき");
}

#[test]
fn stop_uses_worst_gating_window_and_shows_both() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 5 時間枠と 7 日枠の両方が閾値超過なら、高い方を主理由にして両方を残す。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.92,"unifiedWindows":{"five_hour":{"utilization":0.92},"seven_day":{"utilization":0.97}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(
        clean.contains("97% used (seven_day)"),
        "使用率が高い枠を主理由にすべき: {clean}"
    );
    assert!(
        clean.contains("5h 92%") && clean.contains("7d 97%"),
        "両方の枠を併記すべき: {clean}"
    );
    assert!(stop_file.exists());
}

/// Unix 秒を、表示と同じ規則（当日は `HH:MM`、別日は `MM/DD HH:MM`）で整形する。
fn expected_clock(ts: i64) -> String {
    let at = chrono::DateTime::from_timestamp(ts, 0)
        .expect("valid timestamp")
        .with_timezone(&chrono::Local);
    if at.date_naive() == chrono::Local::now().date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%m/%d %H:%M").to_string()
    }
}

#[test]
fn pause_shows_reset_of_the_triggering_window() {
    // 再開時刻は停止した枠自身のリセットから決める。top-level の `resetsAt` は
    // `rateLimitType` が指す枠（実データでは overage）のもので、5 時間枠の復帰時刻ではない。
    let now = chrono::Local::now().timestamp();
    let five_hour_reset = now + 3600;
    let overage_reset = now + 7200;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed_warning","rateLimitType":"overage","utilization":1.03,"resetsAt":{overage_reset},"unifiedWindows":{{"five_hour":{{"utilization":0.95,"resetsAt":{five_hour_reset}}}}}}}}}"#
    );
    let clean = strip_ansi(&run_process_with_opts(&input, None, None, 90));
    assert!(clean.contains("Rate limit pause"), "{clean}");
    let expected =
        expected_clock(five_hour_reset + crate::rate_control::RESET_PROPAGATION_GRACE_SECS);
    assert!(
        clean.contains(&expected),
        "停止した枠自身のリセットから再開時刻を出すべき（{expected} を期待）: {clean}"
    );
    let forbidden = expected_clock(overage_reset);
    assert!(
        !clean.contains(&forbidden),
        "追加課金枠のリセット時刻を出してはいけない（{forbidden}）: {clean}"
    );
}

#[test]
fn five_hour_over_threshold_pauses_instead_of_stopping() {
    // 実際に起きた事故の再現: 5h 90%（閾値ちょうど）/ 7d 43% で、5h のリセットは 10 分後。
    // 週次枠には余裕があり、デッドラインまでの実行余力も残っているので、恒久停止では
    // なく 5 時間枠のリセットまでの一時停止にする。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let pause_file = crate::rate_control::pause_path_for(&stop_file);
    let five_hour_reset = chrono::Local::now().timestamp() + 600;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed","rateLimitType":"five_hour","utilization":0.9,"unifiedWindows":{{"five_hour":{{"utilization":0.9,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.43}}}}}}}}"#
    );
    let clean = strip_ansi(&run_process_with_opts(&input, None, Some(&stop_file), 90));
    assert!(clean.contains("Rate limit pause"), "{clean}");
    assert!(
        !stop_file.exists(),
        "5 時間枠の枯渇で恒久停止してはいけない（待てば回復する）"
    );
    let state = crate::rate_control::read_pause(&pause_file)
        .unwrap()
        .expect("pause file が作成されるべき");
    assert_eq!(
        state.resume_at,
        five_hour_reset + crate::rate_control::RESET_PROPAGATION_GRACE_SECS
    );
    assert_eq!(state.window, "five_hour");
}

#[test]
fn weekly_over_threshold_stops_permanently() {
    // 週次枠は実行全体のデッドラインと同じ周期なので、待っても回復しない。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let seven_day_reset = chrono::Local::now().timestamp() + 3600;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed_warning","rateLimitType":"seven_day","utilization":0.95,"unifiedWindows":{{"five_hour":{{"utilization":0.2,"resetsAt":{seven_day_reset}}},"seven_day":{{"utilization":0.95,"resetsAt":{seven_day_reset}}}}}}}}}"#
    );
    let clean = strip_ansi(&run_process_with_opts(&input, None, Some(&stop_file), 90));
    assert!(clean.contains("auto-stop"), "{clean}");
    assert!(stop_file.exists(), "週次枠の枯渇は恒久停止すべき");
    assert!(
        !crate::rate_control::pause_path_for(&stop_file).exists(),
        "恒久停止のときに一時停止を書いてはいけない"
    );
}

#[test]
fn five_hour_stop_explains_why_it_could_not_pause() {
    // リセット時刻が読めない 5 時間枠は、いつ再開してよいか確定できないので恒久停止に
    // 倒す。その理由を出さないと、なぜ待てなかったのかがログから分からない。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.95,"unifiedWindows":{"five_hour":{"utilization":0.95},"seven_day":{"utilization":0.3}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(
        clean.contains("reset time unavailable"),
        "恒久停止に倒した理由を出すべき: {clean}"
    );
    assert!(stop_file.exists());
}

#[test]
fn rejected_by_five_hour_window_pauses_until_it_resets() {
    // 5 時間枠だけが原因の拒否は、その枠のリセットまで待てば再開できる。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let five_hour_reset = chrono::Local::now().timestamp() + 900;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour","isUsingOverage":false,"overageInUse":false,"unifiedWindows":{{"five_hour":{{"utilization":1.0,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.43}}}}}}}}"#
    );
    let clean = strip_ansi(&run_process_with_opts(&input, None, Some(&stop_file), 90));
    assert!(clean.contains("rejected"), "{clean}");
    assert!(clean.contains("Pausing until"), "{clean}");
    assert!(
        !stop_file.exists(),
        "5 時間枠起因の拒否で恒久停止すべきでない"
    );
    let state = crate::rate_control::read_pause(&crate::rate_control::pause_path_for(&stop_file))
        .unwrap()
        .expect("pause file が作成されるべき");
    assert_eq!(
        state.resume_at,
        five_hour_reset + crate::rate_control::RESET_PROPAGATION_GRACE_SECS
    );
}

#[test]
fn rejected_pause_reason_does_not_claim_a_threshold_breach() {
    // 拒否は閾値超過とは別の理由で起きる。実データでは 5 時間枠が閾値未満でも
    // 拒否される。`Basis::reason` をそのまま書くと `five_hour 42% >= threshold 90%`
    // という成立していない不等式が pause file に残り、デッドライン超過時の停止理由
    // としてもそのまま出るため、後から「なぜ待っていたのか」を誤読する。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let five_hour_reset = chrono::Local::now().timestamp() + 900;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour","isUsingOverage":false,"overageInUse":false,"unifiedWindows":{{"five_hour":{{"utilization":0.42,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.43}}}}}}}}"#
    );
    run_process_with_opts(&input, None, Some(&stop_file), 90);

    let state = crate::rate_control::read_pause(&crate::rate_control::pause_path_for(&stop_file))
        .unwrap()
        .expect("pause file が作成されるべき");
    assert!(
        !state.reason.contains(">= threshold"),
        "成立していない閾値の不等式を理由にしてはいけない: {}",
        state.reason
    );
    assert!(
        state.reason.contains("rejected"),
        "拒否が理由であることを残すべき: {}",
        state.reason
    );
    assert!(
        state.reason.contains("42%"),
        "実測の使用率を残すべき: {}",
        state.reason
    );
}

/// 閾値超過で待つ場合は、従来どおり不等式を理由に残す（こちらは事実）。
#[test]
fn threshold_pause_reason_keeps_the_inequality() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let five_hour_reset = chrono::Local::now().timestamp() + 600;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed","rateLimitType":"five_hour","utilization":0.9,"unifiedWindows":{{"five_hour":{{"utilization":0.9,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.43}}}}}}}}"#
    );
    run_process_with_opts(&input, None, Some(&stop_file), 90);

    let state = crate::rate_control::read_pause(&crate::rate_control::pause_path_for(&stop_file))
        .unwrap()
        .expect("pause file が作成されるべき");
    assert_eq!(state.reason, "five_hour 90% >= threshold 90%");
}

#[test]
fn rejected_while_using_overage_stops_permanently() {
    // 追加課金枠まで使い切った拒否は、5 時間枠のリセットを待っても再開できない
    // （実データでは復旧が 28 日先）。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let five_hour_reset = chrono::Local::now().timestamp() + 900;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour","isUsingOverage":true,"unifiedWindows":{{"five_hour":{{"utilization":1.0,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.43}}}}}}}}"#
    );
    let _ = strip_ansi(&run_process_with_opts(&input, None, Some(&stop_file), 90));
    assert!(
        stop_file.exists(),
        "追加課金枠を使い切った拒否は恒久停止すべき"
    );
}

#[test]
fn rejected_stops_when_weekly_window_is_also_exhausted() {
    // 週次枠も閾値に触れているなら、5 時間枠のリセットを待っても再開できない。
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    let five_hour_reset = chrono::Local::now().timestamp() + 900;
    let input = format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour","isUsingOverage":false,"unifiedWindows":{{"five_hour":{{"utilization":1.0,"resetsAt":{five_hour_reset}}},"seven_day":{{"utilization":0.95}}}}}}}}"#
    );
    let _ = strip_ansi(&run_process_with_opts(&input, None, Some(&stop_file), 90));
    assert!(stop_file.exists(), "週次枠も枯れているなら恒久停止すべき");
}

#[test]
fn allowed_status_stops_when_gating_window_exceeds_threshold() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 閾値を警告閾値より低く設定した場合、`allowed` のままでも超過し得る。
    // ここで判定しないと停止が漏れる。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.85},"seven_day":{"utilization":0.3}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 80));
    assert!(
        clean.contains("85% used (five_hour)"),
        "allowed でも閾値超過なら停止すべき: {clean}"
    );
    assert!(stop_file.exists(), "stop file が作成されるべき");
}

#[test]
fn allowed_status_below_threshold_stays_silent() {
    // 閾値未満の `allowed` は従来どおり黙る（480 件/13 セッションの高頻度イベント）。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.5},"seven_day":{"utilization":0.3}}}}"#;
    assert_eq!(strip_ansi(&run_process(input)), "");
}

#[test]
fn legacy_overage_warning_without_windows_does_not_stop() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // `unifiedWindows` を持たない形式でも、追加課金枠の使用率では停止しない。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"overage","utilization":1.03}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(!clean.contains("Rate limit auto-stop"), "{clean}");
    assert!(!stop_file.exists());
    assert!(clean.contains("103%"), "警告自体は表示する: {clean}");
}

#[test]
fn legacy_gating_warning_without_windows_still_stops() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // `unifiedWindows` を持たない形式の 5 時間枠警告は従来どおり停止する。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.95}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(clean.contains("95% used (five_hour)"), "{clean}");
    assert!(stop_file.exists());
}

#[test]
fn rejected_stops_regardless_of_limit_type() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // `rejected` はリクエストが実際に拒否された結果なので、枠の種類に依らず停止する。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"overage","unifiedWindows":{"five_hour":{"utilization":0.1}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(clean.contains("rejected"), "{clean}");
    assert!(
        stop_file.exists(),
        "5 時間枠が空いていても拒否されたら停止すべき"
    );
}

#[test]
fn malformed_window_utilization_is_ignored() {
    let tmp = tempfile::TempDir::new().unwrap();
    let stop_file = tmp.path().join("stop");
    // 使用率が読めない枠（文字列・負値）は判定に使えないので無視し、読める枠だけで
    // 判定する。ここでは 7 日枠だけが有効で閾値未満なので停止しない。
    let input = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.99,"unifiedWindows":{"five_hour":{"utilization":"broken"},"seven_day":{"utilization":0.2}}}}"#;
    let clean = strip_ansi(&run_process_with_opts(input, None, Some(&stop_file), 90));
    assert!(
        !clean.contains("Rate limit auto-stop"),
        "壊れた枠を理由に停止してはいけない: {clean}"
    );
    assert!(!stop_file.exists());
    assert!(clean.contains("7d 20%"), "読める枠だけ併記する: {clean}");
}

#[test]
fn resets_today_shows_time_only() {
    // 当日中のリセットは従来どおり HH:MM のみ（日付でノイズを増やさない）。
    let today_noon = chrono::Local::now()
        .date_naive()
        .and_hms_opt(12, 0, 0)
        .expect("valid time");
    let ts = today_noon
        .and_local_timezone(chrono::Local)
        .earliest()
        .expect("resolvable local time")
        .timestamp();
    let info: serde_json::Value = serde_json::json!({ "resetsAt": ts });
    let result = format_resets_at(&info);
    assert_eq!(result, " resets 12:00", "当日は時刻のみのはず: {result}");
}

#[test]
fn resets_on_another_day_includes_date() {
    // seven_day 枠や overage 枠のリセットは最大 1 か月先になる。時刻だけだと
    // 「今日のその時刻に回復する」と誤読されるため日付を添える。
    let ts = (chrono::Local::now() + chrono::Duration::days(28)).timestamp();
    let info: serde_json::Value = serde_json::json!({ "resetsAt": ts });
    let result = format_resets_at(&info);
    assert!(
        result.starts_with(" resets ") && result.contains('/'),
        "翌日以降は日付付きで表示すべき: {result}"
    );
}

/// 使用率（0.0〜1.0）を % に換算する掛け算の誤差で、閾値ちょうどの使用率を見逃さない。
/// `0.57 * 100.0` は `56.99999999999999` になり、「57% used」と表示しながら閾値 57 の
/// 判定（`>=`）が成り立っていなかった（閾値 29 / 57 / 58 で起きる）。
#[test]
fn utilization_exactly_at_the_threshold_stops_despite_float_error() {
    for (threshold, utilization) in [(29u8, "0.29"), (57, "0.57"), (58, "0.58")] {
        // unifiedWindows の枠（判定の本線）
        let tmp = tempfile::TempDir::new().unwrap();
        let stop_file = tmp.path().join("stop");
        let input = format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed_warning","rateLimitType":"seven_day","utilization":{utilization},"unifiedWindows":{{"seven_day":{{"utilization":{utilization},"resetsAt":4102444800}}}}}}}}"#
        );
        let clean = strip_ansi(&run_process_with_opts(
            &input,
            None,
            Some(&stop_file),
            threshold,
        ));
        assert!(
            clean.contains("auto-stop"),
            "threshold {threshold}: {clean}"
        );
        assert!(stop_file.exists(), "threshold {threshold}");

        // unifiedWindows を持たない形式（top-level の utilization へのフォールバック）
        let tmp = tempfile::TempDir::new().unwrap();
        let stop_file = tmp.path().join("stop");
        let input = format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed_warning","rateLimitType":"seven_day","utilization":{utilization}}}}}"#
        );
        let clean = strip_ansi(&run_process_with_opts(
            &input,
            None,
            Some(&stop_file),
            threshold,
        ));
        assert!(
            clean.contains("auto-stop"),
            "fallback threshold {threshold}: {clean}"
        );
        assert!(stop_file.exists(), "fallback threshold {threshold}");
    }
}

#[test]
fn reset_times_at_the_edge_of_the_calendar_do_not_panic() {
    // 現地時刻へ直すと chrono の範囲を超える値で `date_naive()` が panic していた（壊れた
    // resetsAt で format-stream が落ち、自動停止の途中なら停止シグナルも書かれない）。
    // 時間帯に依存しないよう、+09:00 の Local の値を直接作る。
    use crate::format_stream::rate_limit::format_reset_datetime;
    let offset = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
    let local = |ts: i64| {
        chrono::DateTime::<chrono::Local>::from_naive_utc_and_offset(
            chrono::DateTime::from_timestamp(ts, 0).unwrap().naive_utc(),
            offset,
        )
    };
    let now = local(1_800_000_000); // 2027-01-15 17:00 (+09:00)
    assert_eq!(format_reset_datetime(local(8_210_266_876_799), now), None);
    assert_eq!(
        format_reset_datetime(local(1_800_000_000 + 60), now).as_deref(),
        Some("17:01")
    );
    assert_eq!(
        format_reset_datetime(local(1_800_000_000 + 86_400), now).as_deref(),
        Some("01/16 17:00")
    );
}
