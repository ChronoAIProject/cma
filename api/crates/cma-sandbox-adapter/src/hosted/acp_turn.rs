//! Classify native failures before interpreting a successful turn result.
use serde_json::Value;

// formal: blocked — Project the original JSON error, metadata and native response in that order. | Serde JSON and runtime decode | A warning is advisory and never overrides a valid response. A native error always wins. | provider_failure_metadata_overrides_end_turn
pub fn outcome<T>(
    frame: &Value,
    bounded_error_json: bool,
    refuse: impl FnOnce(&str, bool, bool) -> T,
    unknown: impl FnOnce() -> T,
    decode: impl FnOnce(&Value) -> T,
) -> T {
    if let Some(error) = frame.get("error") {
        return refuse(
            error
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(""),
            bounded_error_json,
            frame.get("result").is_none(),
        );
    }
    let Some(result) = frame.get("result") else {
        return unknown();
    };
    if let Some(failure) = result.pointer("/_meta/jetbrains/air/sessionFailure") {
        let severity = failure.get("severity").and_then(serde_json::Value::as_str);
        if !failure.is_null() && severity != Some("warning") {
            return refuse(
                failure
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(""),
                bounded_error_json,
                severity == Some("error"),
            );
        }
    }
    decode(result)
}
