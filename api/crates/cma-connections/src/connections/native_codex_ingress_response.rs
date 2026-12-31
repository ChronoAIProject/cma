//! Borrowed inspection for the future qualified native response owner.

use serde_json::Value;

use super::ingress_protocol::NativeFrameError;

#[derive(Debug, PartialEq)]
pub(super) enum NativeResponseView<'a> {
    Result(&'a Value),
    Completed { login_id: &'a str, success: bool },
    Ignore,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native response owner qualification pending")
)]
// formal: core — Select the exact reply before inspecting a borrowed login notification. | rules::native_reply
pub(super) fn inspect_response(
    frame: &Value,
    expected_id: u64,
) -> Result<NativeResponseView<'_>, NativeFrameError> {
    use crate::rules::NativeReply;
    match crate::rules::native_reply(
        frame.get("id").and_then(Value::as_u64),
        expected_id,
        frame.get("result"),
    ) {
        NativeReply::ReturnResult(result) => return Ok(NativeResponseView::Result(result)),
        NativeReply::MissingResult => return Err(NativeFrameError::Unavailable),
        NativeReply::InspectNotification => {}
    }
    if let Some((login_id, success)) = crate::rules::native_login_notification(
        frame.get("method").and_then(Value::as_str),
        frame.pointer("/params/loginId").and_then(Value::as_str),
        frame.pointer("/params/success").and_then(Value::as_bool),
    ) {
        return Ok(NativeResponseView::Completed { login_id, success });
    }
    Ok(NativeResponseView::Ignore)
}

#[cfg(test)]
#[path = "native_codex_ingress_response_tests.rs"]
mod tests;
