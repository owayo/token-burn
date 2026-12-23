use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

/// Claude stream-json の result イベントから導出されるタスク結果分類。
#[derive(Debug, PartialEq, Eq)]
pub enum ResultClass {
    /// 成功、または分類に使える result イベントが無い（他要因で判定すべき）。
    Success,
    /// 週次/日次リセットまでレート制限に達した。
    RateLimited,
    /// プロバイダ側のリトライ可能なエラー（5xx など）。次回実行で再試行可能。
    Retryable(String),
    /// プロバイダ側で恒久的にエラーとなった。
    Failed(String),
    /// `--resume` に渡したセッションが見つからなかった（transcript が消えている等）。
    /// 会話が 1 ターンも始まっていないので、新規セッションで始め直せる。
    ResumeUnavailable(String),
}

impl ResultClass {
    /// `token-burn classify-result` の終了コード表現。
    pub fn exit_code(&self) -> i32 {
        match self {
            ResultClass::Success => 0,
            ResultClass::Failed(_) => 1,
            ResultClass::RateLimited => 2,
            ResultClass::Retryable(_) => 3,
            ResultClass::ResumeUnavailable(_) => 4,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            ResultClass::Success | ResultClass::RateLimited => None,
            ResultClass::Failed(m)
            | ResultClass::Retryable(m)
            | ResultClass::ResumeUnavailable(m) => Some(m.as_str()),
        }
    }
}

/// `claude --resume <id>` が対象のセッションを見つけられなかったときのエラー文。
///
/// 実測（Claude Code 2.1.280 / 2.1.357）では exit 1 と共に
/// `{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,
/// "errors":["No conversation found with session ID: <id>"]}` が出る（`result` 文字列は無い）。
const RESUME_NOT_FOUND_MESSAGE: &str = "No conversation found with session ID";

/// 同じ失敗を表す構造化された理由（`startup_failure_reason`）。2.1.357 では上の文言と
/// 両方が付く（実測）。エラー文は版によって変わり得るので、こちらでも判定する。
const RESUME_NOT_FOUND_REASON: &str = "resume_target_not_found";

/// result イベントのメッセージ。`result` 文字列が無ければ `errors[]` を `; ` で連結する。
///
/// 起動直後に失敗した result（`error_during_execution`）は `result` を持たず `errors[]`
/// だけを持つ。`result` だけを見ていた頃は、エラー記録が空文字になって原因を追えなかった。
pub fn result_message(result: &serde_json::Value) -> Option<String> {
    if let Some(text) = result.get("result").and_then(|r| r.as_str()) {
        return Some(text.to_string());
    }
    let errors: Vec<&str> = result
        .get("errors")
        .and_then(|e| e.as_array())?
        .iter()
        .filter_map(|e| e.as_str())
        .filter(|e| !e.is_empty())
        .collect();
    (!errors.is_empty()).then(|| errors.join("; "))
}

/// 「`--resume` したセッションが存在しない」ことを示す result か。
///
/// 任意のエラー文で判定しない。起動時の実行エラー（`error_during_execution`）で、
/// この試行で会話が 1 ターンも進んでおらず（`num_turns: 0`）、かつ `startup_failure_reason`
/// か `errors[]` の文言がセッションの不存在を示すときだけ。取り違えると、本当に失敗した
/// タスクを「まだ始まっていない」と見なして新規セッションで二重に実行してしまう。
/// `num_turns` を見るのは、作業が進んだ後に同じ文言が混ざっても、元のプロンプトから
/// やり直させないため（ターンが進んでいれば、やり直しは二重実行になる）。
fn is_resume_not_found(result: &serde_json::Value) -> bool {
    result.get("subtype").and_then(|s| s.as_str()) == Some("error_during_execution")
        && result.get("num_turns").and_then(|n| n.as_u64()) == Some(0)
        && (result["startup_failure_reason"].as_str() == Some(RESUME_NOT_FOUND_REASON)
            || result
                .get("errors")
                .and_then(|e| e.as_array())
                .is_some_and(|errors| {
                    errors
                        .iter()
                        .filter_map(|e| e.as_str())
                        .any(|e| e.contains(RESUME_NOT_FOUND_MESSAGE))
                }))
}

/// 何もせずに終わった通知のターンの result か。
///
/// Claude Code は、メインのターンが終わってもバックグラウンドのサブエージェントが走って
/// いれば、その終了通知を受けて通知のターン（`origin.kind:"task-notification"`）を始め、
/// ターンごとに result を出す。メインのターンがレート制限（429）で終わった実行では、この
/// 通知のターンがモデルを 1 度も呼ばずに `num_turns:0`・`is_error:false`・`result:""` で
/// 終わっていた（実ログ 3 件。1 件は 3 つ続いた）。これを最後の result として分類すると
/// 「成功」になり、中断したタスクを state.json に処理済みとして記録し、中断したセッションを
/// resume.json に保存しない。次の実行でも再開されず、作業が失われる。
///
/// 読み飛ばすのはこの形に限る。正常な実行でも通知のターンの result が最後に来るが、その
/// ときはモデルが通知に応答して作業を続けている（`num_turns` が 1 以上）ので、その結果で
/// 分類するのが正しい。別の `origin`、`num_turns` の無いもの、失敗した通知のターン
/// （`is_error:true`）も読み飛ばさない。広げると、実行の最後に起きたことを見落とす。
fn is_idle_notification_turn(result: &serde_json::Value) -> bool {
    result["origin"]["kind"].as_str() == Some("task-notification")
        && result["num_turns"].as_u64() == Some(0)
        && result["is_error"].as_bool() != Some(true)
}

/// 分類と再開の両方で、末尾の何もしなかった通知ターンを読み飛ばす。
/// そのような通知ターンしか無い場合は、最後の result を使う。
#[derive(Default)]
pub(crate) struct ResultEvents {
    selected: Option<Value>,
}

impl ResultEvents {
    pub(crate) fn push(&mut self, result: Value) {
        if !is_idle_notification_turn(&result)
            || self.selected.as_ref().is_none_or(is_idle_notification_turn)
        {
            self.selected = Some(result);
        }
    }

    pub(crate) fn into_selected(self) -> Option<Value> {
        self.selected
    }
}

#[derive(Deserialize)]
struct EventType<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
}

/// 必要な種類のイベントだけを展開する。行バッファはファイル全体で使い回す。
pub(crate) fn read_events(
    mut reader: impl BufRead,
    wanted: &[&str],
    mut visit: impl FnMut(Value),
) -> io::Result<()> {
    let mut line = String::new();
    while reader.read_line(&mut line)? != 0 {
        let event = line.trim();
        if event.starts_with('{')
            && !serde_json::from_str::<EventType<'_>>(event)
                .is_ok_and(|header| !wanted.contains(&header.kind.as_ref()))
        {
            // ヘッダーの読み取りに失敗した場合も同じ規則で読む。type が重複した行では
            // 従来どおり Value が採る最後の値に従い、壊れた JSON 行は読み飛ばす。
            if let Ok(value) = serde_json::from_str::<Value>(event)
                && value["type"]
                    .as_str()
                    .is_some_and(|kind| wanted.contains(&kind))
            {
                visit(value);
            }
        }
        line.clear();
    }
    Ok(())
}

/// jsonl ファイルから分類に使う `"type":"result"` イベント（[`ResultEvents`]）を
/// 取り出して分類する。
/// ファイルが存在しない場合は Success（result イベントなしと等価）として扱うが、
/// 権限エラーや I/O エラーで読めない場合は Failed として返す（成功扱いで
/// state.json に誤記録するのを防ぐ）。
pub fn classify_jsonl(path: &Path) -> ResultClass {
    match File::open(path)
        .map(BufReader::new)
        .and_then(classify_reader)
    {
        Ok(class) => class,
        Err(e) if e.kind() == io::ErrorKind::NotFound => ResultClass::Success,
        Err(e) => ResultClass::Failed(format!("failed to read jsonl {}: {e}", path.display())),
    }
}

fn classify_reader(reader: impl BufRead) -> io::Result<ResultClass> {
    let mut results = ResultEvents::default();
    read_events(reader, &["result"], |value| results.push(value))?;
    Ok(results
        .into_selected()
        .as_ref()
        .map_or(ResultClass::Success, classify_result))
}

#[cfg(test)]
pub(crate) fn classify_content(content: &str) -> ResultClass {
    classify_reader(content.as_bytes()).unwrap()
}

fn classify_result(v: &Value) -> ResultClass {
    let is_error = v.get("is_error").and_then(|b| b.as_bool()).unwrap_or(false);
    if !is_error {
        return ResultClass::Success;
    }

    let message = result_message(v).unwrap_or_default();

    if is_resume_not_found(v) {
        return ResultClass::ResumeUnavailable(message);
    }

    if is_rate_limit_message(&message) {
        return ResultClass::RateLimited;
    }

    let status = v.get("api_error_status").and_then(|s| s.as_u64());
    if let Some(status) = status
        && is_retryable_status(status)
    {
        return ResultClass::Retryable(message);
    }

    // HTTP ステータスが無い（`api_error_status` が null）まま `terminal_reason` が
    // `api_error` で終わったケースは、HTTP 応答そのものが返っていない = 接続断や名前
    // 解決失敗といったトランスポート層の一時障害を意味する。実ログでは
    //   "API Error: Connection closed mid-response. The response above may be incomplete."
    //   "API Error: Unable to connect to API (ENOTFOUND)"
    // が該当し、13 セッション中 5 セッションで発生していた。恒久エラー（Failed）に
    // 落とすとワーカーごと停止して以降のターゲットが 1 件も処理されないため、次回実行で
    // 再処理できる Retryable として扱う。認証エラーや不正リクエストは HTTP ステータスを
    // 伴うため、この分岐には入らず従来どおり Failed のままになる。
    if status.is_none() && v.get("terminal_reason").and_then(|r| r.as_str()) == Some("api_error") {
        return ResultClass::Retryable(message);
    }

    ResultClass::Failed(message)
}

/// `"Claude AI usage limit reached|<timestamp>"` のようなレート制限メッセージを検出する。
fn is_rate_limit_message(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    if lower.contains("usage limit reached") {
        return true;
    }
    // 実ログで観測される上限到達メッセージ群:
    //   "You've hit your session limit · resets 3am (Asia/Tokyo)"
    //   "You've hit your org's monthly spend limit · run /usage-credits to raise it, ..."
    // いずれも再試行では回復せず、api_error_status=429 のため Retryable へ落ちると
    // 残りのターゲット全件にエラー行が出続ける。上限到達として扱う。
    if let Some(idx) = lower.find("hit your")
        && lower[idx..].contains("limit")
    {
        return true;
    }
    // "resets <時刻><am|pm>" のパターンに厳密にマッチする。
    // `after.contains("am")` のような緩い判定だと、数字と "am"/"pm" が離れた位置にある
    // 一般のエラーメッセージを誤って RateLimited 扱いして state.json への記録を欠落させる。
    if let Some(idx) = lower.find("resets ") {
        return starts_with_clock_time(&lower[idx + "resets ".len()..]);
    }
    false
}

/// `"3am"` / `"12pm"` / `"2:30am"` のような時刻表記で始まるか判定する。
///
/// 分を含む `"resets 2:30am (Asia/Tokyo)"` は実ログで観測される表記だが、`":"` を
/// 単純な非数字として打ち切ると `":30am"` が残って am/pm 判定に失敗し、上限到達を
/// 取りこぼしていた。任意の `":<分>"` を明示的に読み飛ばす。
fn starts_with_clock_time(s: &str) -> bool {
    let bytes = s.as_bytes();
    let digits_from = |start: usize| {
        let mut i = start;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        i
    };

    // 時（1 桁以上の数字）
    let mut pos = digits_from(0);
    if pos == 0 {
        return false;
    }
    // 任意の ":<分>"。":" の後に数字が無ければ時刻表記ではない。
    if bytes.get(pos) == Some(&b':') {
        let minutes_end = digits_from(pos + 1);
        if minutes_end == pos + 1 {
            return false;
        }
        pos = minutes_end;
    }
    s[pos..].starts_with("am") || s[pos..].starts_with("pm")
}

/// リトライ可能な HTTP ステータス（5xx および 408/429）か判定する。
fn is_retryable_status(status: u64) -> bool {
    matches!(status, 408 | 429) || (500..600).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_empty_content_is_success() {
        assert_eq!(classify_content(""), ResultClass::Success);
    }

    #[test]
    fn classify_without_result_is_success() {
        let input = r#"{"type":"system","subtype":"init"}"#;
        assert_eq!(classify_content(input), ResultClass::Success);
    }

    #[test]
    fn classify_successful_result_is_success() {
        let input = r#"{"type":"result","is_error":false,"result":"done"}"#;
        assert_eq!(classify_content(input), ResultClass::Success);
    }

    #[test]
    fn classify_api_error_529_is_retryable() {
        let input = r#"{"type":"result","is_error":true,"api_error_status":529,"result":"API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment."}"#;
        match classify_content(input) {
            ResultClass::Retryable(msg) => {
                assert!(msg.contains("529 Overloaded"));
            }
            other => panic!("expected Retryable, got {other:?}"),
        }
    }

    #[test]
    fn classify_api_error_500_is_retryable() {
        let input = r#"{"type":"result","is_error":true,"api_error_status":500,"result":"Internal server error"}"#;
        match classify_content(input) {
            ResultClass::Retryable(_) => {}
            other => panic!("expected Retryable, got {other:?}"),
        }
    }

    #[test]
    fn classify_api_error_429_is_retryable() {
        let input = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"Too many requests"}"#;
        match classify_content(input) {
            ResultClass::Retryable(_) => {}
            other => panic!("expected Retryable, got {other:?}"),
        }
    }

    #[test]
    fn classify_api_error_400_is_failed() {
        let input =
            r#"{"type":"result","is_error":true,"api_error_status":400,"result":"Bad request"}"#;
        match classify_content(input) {
            ResultClass::Failed(msg) => {
                assert_eq!(msg, "Bad request");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn classify_rate_limit_result_is_rate_limited() {
        let input = r#"{"type":"result","is_error":true,"result":"Claude AI usage limit reached. Rate limit resets 9pm."}"#;
        assert_eq!(classify_content(input), ResultClass::RateLimited);
    }

    #[test]
    fn classify_rate_limit_with_am_marker() {
        let input = r#"{"type":"result","is_error":true,"result":"limit reached - resets 3am"}"#;
        assert_eq!(classify_content(input), ResultClass::RateLimited);
    }

    #[test]
    fn classify_uses_last_result_event() {
        // 最後の result イベントのみが分類対象になる
        let input = "\
{\"type\":\"result\",\"is_error\":false,\"result\":\"first ok\"}\n\
{\"type\":\"result\",\"is_error\":true,\"api_error_status\":529,\"result\":\"529 Overloaded\"}\n";
        match classify_content(input) {
            ResultClass::Retryable(msg) => assert!(msg.contains("529")),
            other => panic!("expected Retryable, got {other:?}"),
        }
    }

    #[test]
    fn classify_ignores_invalid_json() {
        let input = "not json\n{\"type\":\"result\",\"is_error\":true,\"result\":\"err\"}\n";
        match classify_content(input) {
            ResultClass::Failed(msg) => assert_eq!(msg, "err"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn classify_jsonl_missing_file_is_success() {
        let path = std::path::Path::new("/nonexistent/token-burn-missing.jsonl");
        assert_eq!(classify_jsonl(path), ResultClass::Success);
    }

    /// 権限エラーや I/O エラーでファイルが読めない場合は Failed として扱う。
    /// （NotFound 以外のエラーを Success と誤分類すると state.json に誤記録されてしまう）
    #[test]
    fn classify_jsonl_io_error_is_failed() {
        // 既存のディレクトリをパスとして渡すと EISDIR で読み込み失敗するため、
        // NotFound 以外の I/O エラー経路を確認できる。
        let dir = tempfile::tempdir().unwrap();
        match classify_jsonl(dir.path()) {
            ResultClass::Failed(msg) => assert!(msg.contains("failed to read jsonl")),
            other => panic!("expected Failed for I/O error, got {other:?}"),
        }
    }

    #[test]
    fn classify_jsonl_fails_on_invalid_utf8_after_a_result() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            tmp.path(),
            b"{\"type\":\"result\",\"is_error\":false}\n\xff",
        )
        .unwrap();
        assert!(matches!(classify_jsonl(tmp.path()), ResultClass::Failed(_)));
    }

    #[test]
    fn classify_reader_handles_escaped_types_and_keeps_the_last_valid_result() {
        let input = [
            r#"{"type":"result","type":"assistant","is_error":false}"#,
            r#"{"type":"res\u0075lt","is_error":true,"api_error_status":503,"result":"unavailable"}"#,
            r#"{"type":"result","is_error":false,"broken":}"#,
            r#"{"type":"assistant","message":{"type":"result","is_error":false}}"#,
        ]
        .join("\r\n");
        let reader = BufReader::with_capacity(7, input.as_bytes());
        assert_eq!(
            classify_reader(reader).unwrap(),
            ResultClass::Retryable("unavailable".to_string())
        );
    }

    #[test]
    fn classify_jsonl_reads_file_content() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            tmp.path(),
            r#"{"type":"result","is_error":true,"api_error_status":503,"result":"Service Unavailable"}"#,
        )
        .unwrap();
        match classify_jsonl(tmp.path()) {
            ResultClass::Retryable(msg) => assert_eq!(msg, "Service Unavailable"),
            other => panic!("expected Retryable, got {other:?}"),
        }
    }

    #[test]
    fn exit_code_mapping() {
        assert_eq!(ResultClass::Success.exit_code(), 0);
        assert_eq!(ResultClass::Failed("x".to_string()).exit_code(), 1);
        assert_eq!(ResultClass::RateLimited.exit_code(), 2);
        assert_eq!(ResultClass::Retryable("x".to_string()).exit_code(), 3);
    }

    #[test]
    fn message_for_failed_and_retryable() {
        assert_eq!(ResultClass::Failed("f".to_string()).message(), Some("f"));
        assert_eq!(ResultClass::Retryable("r".to_string()).message(), Some("r"));
        assert_eq!(ResultClass::Success.message(), None);
        assert_eq!(ResultClass::RateLimited.message(), None);
    }

    #[test]
    fn is_retryable_status_covers_5xx() {
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(502));
        assert!(is_retryable_status(529));
        assert!(is_retryable_status(599));
        assert!(!is_retryable_status(499));
        assert!(!is_retryable_status(600));
    }

    #[test]
    fn is_retryable_status_covers_429_and_408() {
        assert!(is_retryable_status(408));
        assert!(is_retryable_status(429));
    }

    #[test]
    fn classify_rate_limit_takes_precedence_over_retryable_status() {
        // usage limit reached メッセージは api_error_status=429 より優先される
        let input = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"Claude AI usage limit reached"}"#;
        assert_eq!(classify_content(input), ResultClass::RateLimited);
    }

    #[test]
    fn classify_is_error_without_status_falls_to_failed() {
        // api_error_status がなく、レート制限でもないエラーは Failed
        let input = r#"{"type":"result","is_error":true,"result":"unexpected error"}"#;
        match classify_content(input) {
            ResultClass::Failed(msg) => assert_eq!(msg, "unexpected error"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn classify_is_error_without_message_uses_empty_string() {
        // result フィールドが欠けている場合は空文字列の Failed メッセージ
        let input = r#"{"type":"result","is_error":true}"#;
        match classify_content(input) {
            ResultClass::Failed(msg) => assert_eq!(msg, ""),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn is_rate_limit_message_requires_digit_after_resets() {
        // "resets " の直後が数字でない場合は誤検知しない
        assert!(!is_rate_limit_message("resets soon — please retry pm"));
    }

    #[test]
    fn is_rate_limit_message_requires_am_or_pm_marker() {
        // "resets <digit>" だけでは時刻表記とみなされない
        assert!(!is_rate_limit_message("resets 5 minutes from now"));
    }

    #[test]
    fn is_rate_limit_message_case_insensitive() {
        // 大文字メッセージでも検出する
        assert!(is_rate_limit_message("CLAUDE AI USAGE LIMIT REACHED"));
        assert!(is_rate_limit_message("Resets 11PM"));
    }

    #[test]
    fn is_rate_limit_message_does_not_match_distant_am_pm() {
        // "resets <数字>" の後に直接 am/pm が続かない場合は誤検知しない。
        // 緩いマッチング（after.contains("am")）だと "resets 5 times max ... at 8am" のような
        // 一般エラーメッセージを RateLimited 扱いして state.json の記録を欠落させていた。
        assert!(!is_rate_limit_message(
            "API error: resets 5 times max. Please retry tomorrow at 8am"
        ));
        assert!(!is_rate_limit_message(
            "resets 100 entries before sample.pm processing"
        ));
    }

    #[test]
    fn is_rate_limit_message_matches_multi_digit_clock() {
        // "resets 12pm" / "resets 09am" のような複数桁の時刻表記を検出する
        assert!(is_rate_limit_message("resets 12pm"));
        assert!(is_rate_limit_message("resets 09am tomorrow"));
    }

    /// 実ログに 6 件存在した `resets 2:30am` 表記。`":"` を単なる非数字として
    /// 打ち切ると `":30am"` が残って am/pm 判定に失敗し、api_error_status=429 の
    /// Retryable へ落ちて残りのターゲット全件にエラー行が出続けていた。
    #[test]
    fn classify_session_limit_with_minutes_is_rate_limited() {
        let input = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your session limit · resets 2:30am (Asia/Tokyo)"}"#;
        assert_eq!(classify_content(input), ResultClass::RateLimited);
    }

    /// 実ログの `resets 3am` / `resets 12pm` 表記（分なし）も従来どおり検出する。
    #[test]
    fn classify_session_limit_without_minutes_is_rate_limited() {
        for msg in [
            "You've hit your session limit \u{b7} resets 3am (Asia/Tokyo)",
            "You've hit your session limit \u{b7} resets 12pm (Asia/Tokyo)",
        ] {
            assert!(is_rate_limit_message(msg), "should detect: {msg}");
        }
    }

    /// 月次の支出上限。リセット時刻表記が無いため `resets` 判定では拾えないが、
    /// リトライしても回復しないので Retryable にしてはいけない。
    #[test]
    fn classify_monthly_spend_limit_is_rate_limited() {
        let input = r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage"}"#;
        assert_eq!(classify_content(input), ResultClass::RateLimited);
    }

    #[test]
    fn is_rate_limit_message_matches_clock_with_minutes() {
        assert!(is_rate_limit_message("resets 2:30am"));
        assert!(is_rate_limit_message("resets 11:05pm tomorrow"));
        assert!(is_rate_limit_message("resets 09:00AM"));
    }

    /// `":"` の後に数字が無い表記は時刻ではないので拾わない。
    #[test]
    fn is_rate_limit_message_rejects_colon_without_minutes() {
        assert!(!is_rate_limit_message("resets 2:am"));
        assert!(!is_rate_limit_message("resets 3: pm"));
        assert!(!is_rate_limit_message("resets 5:"));
    }

    /// 「上限に達した」系の文言でも、`hit your` と `limit` が揃わなければ拾わない。
    #[test]
    fn is_rate_limit_message_requires_both_hit_your_and_limit() {
        assert!(!is_rate_limit_message("could not hit your endpoint"));
        assert!(!is_rate_limit_message("limit exceeded for this request"));
        assert!(is_rate_limit_message("You've hit your weekly limit"));
    }

    /// 「上限」系の文言を追加しても、既存の誤検知ガードは崩れていない。
    #[test]
    fn is_rate_limit_message_still_rejects_unrelated_errors() {
        assert!(!is_rate_limit_message(
            "API error: resets 5 times max. Please retry tomorrow at 8am"
        ));
        assert!(!is_rate_limit_message("API Error: 529 Overloaded"));
        assert!(!is_rate_limit_message(""));
    }

    #[test]
    fn starts_with_clock_time_boundaries() {
        assert!(starts_with_clock_time("1am"));
        assert!(starts_with_clock_time("0:00pm rest"));
        // 数字で始まらない / am・pm が続かない / 空文字はいずれも時刻ではない
        assert!(!starts_with_clock_time("am"));
        assert!(!starts_with_clock_time("12"));
        assert!(!starts_with_clock_time("12 am"));
        assert!(!starts_with_clock_time(""));
    }

    #[test]
    fn is_retryable_status_excludes_other_4xx() {
        // 408/429 以外の 4xx は再試行対象外
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(401));
        assert!(!is_retryable_status(404));
    }

    /// 実ログで最も多く観測された接続断。HTTP ステータスを伴わないため、
    /// 恒久エラーではなく再試行可能として扱う（ワーカーを止めない）。
    #[test]
    fn connection_closed_mid_response_is_retryable() {
        let content = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":null,"terminal_reason":"api_error","result":"API Error: Connection closed mid-response. The response above may be incomplete."}"#;
        assert_eq!(
            classify_content(content),
            ResultClass::Retryable(
                "API Error: Connection closed mid-response. The response above may be incomplete."
                    .to_string()
            )
        );
    }

    /// 名前解決失敗も同じくトランスポート層の一時障害。
    #[test]
    fn enotfound_is_retryable() {
        let content = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":null,"terminal_reason":"api_error","result":"API Error: Unable to connect to API (ENOTFOUND)"}"#;
        assert!(matches!(
            classify_content(content),
            ResultClass::Retryable(_)
        ));
    }

    /// `api_error_status` キー自体が無い形でも同じ扱いにする。
    #[test]
    fn missing_api_error_status_key_is_retryable() {
        let content = r#"{"type":"result","is_error":true,"terminal_reason":"api_error","result":"API Error: socket hang up"}"#;
        assert!(matches!(
            classify_content(content),
            ResultClass::Retryable(_)
        ));
    }

    /// HTTP ステータスを伴う恒久エラー（認証失敗など）は従来どおり Failed のまま。
    #[test]
    fn http_status_error_stays_failed() {
        let content = r#"{"type":"result","is_error":true,"api_error_status":401,"terminal_reason":"api_error","result":"authentication_failed"}"#;
        assert_eq!(
            classify_content(content),
            ResultClass::Failed("authentication_failed".to_string())
        );
    }

    /// `terminal_reason` が api_error でない失敗は Failed のまま（過剰な再試行を防ぐ）。
    #[test]
    fn non_api_terminal_reason_stays_failed() {
        let content = r#"{"type":"result","is_error":true,"terminal_reason":"error_during_execution","result":"tool loop aborted"}"#;
        assert_eq!(
            classify_content(content),
            ResultClass::Failed("tool loop aborted".to_string())
        );
    }

    /// レート制限メッセージはトランスポート判定より前に確定する。
    #[test]
    fn rate_limit_wins_over_transport_branch() {
        let content = r#"{"type":"result","is_error":true,"terminal_reason":"api_error","result":"You've hit your org's monthly spend limit"}"#;
        assert_eq!(classify_content(content), ResultClass::RateLimited);
    }

    /// 実測（Claude Code 2.1.280）: 存在しないセッションを `--resume` したときの result。
    /// `result` 文字列は無く、`errors[]` だけを持つ。
    const RESUME_NOT_FOUND: &str = r#"{"type":"result","subtype":"error_during_execution","duration_ms":0,"is_error":true,"num_turns":0,"stop_reason":null,"session_id":"00000000-0000-4000-8000-000000000000","total_cost_usd":0,"errors":["No conversation found with session ID: 00000000-0000-4000-8000-000000000000"],"result_index":0}"#;

    #[test]
    fn missing_resumed_session_is_resume_unavailable() {
        assert_eq!(
            classify_content(RESUME_NOT_FOUND),
            ResultClass::ResumeUnavailable(
                "No conversation found with session ID: 00000000-0000-4000-8000-000000000000"
                    .to_string()
            )
        );
        assert_eq!(classify_content(RESUME_NOT_FOUND).exit_code(), 4);
    }

    /// エラー文が変わっても、構造化された理由があれば再開不能と判定する。ほかの起動時の
    /// 失敗の理由や、会話が進んだ後の result では判定しない。
    #[test]
    fn structured_reason_identifies_a_missing_resumed_session() {
        let reworded = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"errors":["The conversation could not be loaded"],"startup_failure_reason":"resume_target_not_found"}"#;
        assert_eq!(
            classify_content(reworded),
            ResultClass::ResumeUnavailable("The conversation could not be loaded".to_string())
        );
        let held_elsewhere =
            reworded.replace("resume_target_not_found", "session_held_by_background");
        assert!(matches!(
            classify_content(&held_elsewhere),
            ResultClass::Failed(_)
        ));
        let after_progress = reworded.replace("\"num_turns\":0", "\"num_turns\":3");
        assert!(matches!(
            classify_content(&after_progress),
            ResultClass::Failed(_)
        ));
    }

    /// 同じ文言でも起動時の実行エラーでなければ再開不能とは見なさない。取り違えると、
    /// 本当に失敗したタスクを新規セッションで二重に実行してしまう。
    #[test]
    fn resume_unavailable_requires_the_startup_error_shape() {
        let in_result_text = r#"{"type":"result","subtype":"success","is_error":true,"result":"No conversation found with session ID: x"}"#;
        assert!(matches!(
            classify_content(in_result_text),
            ResultClass::Failed(_)
        ));
        let other_startup_error = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"errors":["Invalid API key"]}"#;
        assert_eq!(
            classify_content(other_startup_error),
            ResultClass::Failed("Invalid API key".to_string())
        );
        // 会話が進んだ後の失敗は、同じ文言が混ざっていても再開不能と見なさない
        // （元のプロンプトからやり直すと二重実行になる）
        let after_progress = RESUME_NOT_FOUND.replace("\"num_turns\":0", "\"num_turns\":12");
        assert!(matches!(
            classify_content(&after_progress),
            ResultClass::Failed(_)
        ));
        let without_turns = RESUME_NOT_FOUND.replace("\"num_turns\":0,", "");
        assert!(matches!(
            classify_content(&without_turns),
            ResultClass::Failed(_)
        ));
    }

    /// `result` 文字列が無い失敗では `errors[]` をメッセージに使う（以前は空文字だった）。
    #[test]
    fn errors_array_is_used_when_result_text_is_missing() {
        let content = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["first","","second"]}"#;
        assert_eq!(
            classify_content(content),
            ResultClass::Failed("first; second".to_string())
        );
        // `result` があればそちらを優先する
        let both = r#"{"type":"result","is_error":true,"result":"primary","errors":["secondary"]}"#;
        assert_eq!(
            classify_content(both),
            ResultClass::Failed("primary".to_string())
        );
    }

    #[test]
    fn message_for_resume_unavailable() {
        assert_eq!(
            ResultClass::ResumeUnavailable("gone".to_string()).message(),
            Some("gone")
        );
    }

    /// 実ログの形（ID は置き換え済み）。メインのターンが上限（429）で終わった result。
    const SESSION_LIMIT: &str = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"num_turns":120,"terminal_reason":"api_error","api_error":"usage_limit_reached","result":"You've hit your session limit · resets 1:30am (Asia/Tokyo)","session_id":"00000000-0000-4000-8000-000000000001","result_index":0}"#;

    /// 実ログの形。上限に達した後、サブエージェントの終了通知を受けた通知のターンが、
    /// モデルを呼ばずに終わった result。
    const IDLE_NOTIFICATION: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_api_ms":0,"num_turns":0,"stop_reason":null,"result":"","origin":{"kind":"task-notification","producer":"session-task","runId":"0mvjnhe19-e65760ee"},"session_id":"00000000-0000-4000-8000-000000000001","result_index":1}"#;

    /// 正常に終わったメインのターンの result。
    const MAIN_SUCCESS: &str = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":13,"terminal_reason":"completed","result":"done"}"#;

    /// `from` を `to` に置き換える。置き換え対象が無ければ失敗させ、元の形のまま検査が
    /// 素通りするのを防ぐ。
    fn replaced(event: &str, from: &str, to: &str) -> String {
        assert!(event.contains(from), "{from} not found in {event}");
        event.replace(from, to)
    }

    /// 実ログ 3 件の不具合: 上限到達の後に何もしなかった通知のターンの result が続き、
    /// 最後の result（`is_error:false`）で「成功」と分類されていた。通知が 1 つでも
    /// 3 つでも（実ログに両方ある）、上限到達の result で分類する。
    #[test]
    fn idle_notification_turns_after_a_session_limit_stay_rate_limited() {
        for idle_count in [1, 3] {
            let mut events = vec![SESSION_LIMIT];
            events.extend(std::iter::repeat_n(IDLE_NOTIFICATION, idle_count));
            assert_eq!(
                classify_content(&events.join("\n")),
                ResultClass::RateLimited,
                "{idle_count} idle notification result(s)"
            );
        }
    }

    /// 正常に終わった実行の後に何もしなかった通知のターンが続いても、成功のまま。
    #[test]
    fn idle_notification_turns_after_a_success_stay_success() {
        let content = [MAIN_SUCCESS, IDLE_NOTIFICATION, IDLE_NOTIFICATION].join("\n");
        assert_eq!(classify_content(&content), ResultClass::Success);
    }

    /// 通知に応答したターン（`num_turns` が 1 以上）は正常な実行の最後にも来る。読み飛ばさず、
    /// 従来どおり最後の result で分類する。
    #[test]
    fn notification_turns_that_did_work_are_classified_as_before() {
        // 上限に達した後でも、通知に応答して作業できたなら、その結果（成功）で分類する
        let answered = replaced(
            &replaced(IDLE_NOTIFICATION, "\"num_turns\":0", "\"num_turns\":2"),
            "\"result\":\"\"",
            "\"result\":\"通知を待ちます。\"",
        );
        assert_eq!(
            classify_content(&[SESSION_LIMIT, answered.as_str()].join("\n")),
            ResultClass::Success
        );
        // 成功したメインのターンの後、通知に応答したターンが上限に達したなら、その上限で
        // 分類する（実ログの形）
        let answered_and_limited = replaced(
            SESSION_LIMIT,
            "\"num_turns\":120",
            "\"num_turns\":36,\"origin\":{\"kind\":\"task-notification\",\"producer\":\"session-task\"}",
        );
        assert_eq!(
            classify_content(&[MAIN_SUCCESS, answered_and_limited.as_str()].join("\n")),
            ResultClass::RateLimited
        );
    }

    /// 読み飛ばすのは「何もしなかった通知のターン」の形だけ。条件を 1 つでも欠くものは
    /// 最後の result として従来どおり分類する。
    #[test]
    fn only_idle_notification_turns_are_skipped() {
        let not_idle = [
            // 通知のターンではない
            replaced(
                IDLE_NOTIFICATION,
                r#""origin":{"kind":"task-notification","producer":"session-task","runId":"0mvjnhe19-e65760ee"},"#,
                "",
            ),
            replaced(IDLE_NOTIFICATION, "task-notification", "scheduled-task"),
            // ターン数が分からない
            replaced(IDLE_NOTIFICATION, "\"num_turns\":0,", ""),
        ];
        for last in &not_idle {
            assert_eq!(
                classify_content(&[SESSION_LIMIT, last.as_str()].join("\n")),
                ResultClass::Success,
                "{last}"
            );
        }
        // 失敗した通知のターンは、モデルを呼ばずに終わっていても、その失敗で分類する
        let failed_notification = replaced(
            &replaced(
                IDLE_NOTIFICATION,
                "\"is_error\":false",
                "\"is_error\":true,\"api_error_status\":429",
            ),
            "\"result\":\"\"",
            "\"result\":\"You've hit your session limit · resets 1:30am (Asia/Tokyo)\"",
        );
        assert_eq!(
            classify_content(&[MAIN_SUCCESS, failed_notification.as_str()].join("\n")),
            ResultClass::RateLimited
        );
    }

    /// すべてが何もしなかった通知のターンなら、従来どおり最後の result を使う。
    #[test]
    fn select_result_falls_back_to_the_last_result() {
        assert_eq!(ResultEvents::default().into_selected(), None);
        let idle: serde_json::Value = serde_json::from_str(IDLE_NOTIFICATION).unwrap();
        let mut last = idle.clone();
        last["result_index"] = 2.into();
        let mut results = ResultEvents::default();
        results.push(idle);
        results.push(last.clone());
        assert_eq!(results.into_selected(), Some(last));
        assert_eq!(
            classify_content(&[IDLE_NOTIFICATION, IDLE_NOTIFICATION].join("\n")),
            ResultClass::Success
        );
    }
}
