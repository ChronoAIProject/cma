//! Borrow the exact fields from an admitted sign-in frame.
use serde_json::Value;

use super::observation_policy::hosted_observation_storage;
use super::sign_in_policy::{sign_in_fields, sign_in_frame, SignInFields};

// formal: blocked — Read the actual sign-in options before selecting the original strings. | Serde JSON Value | Apply sign_in_fields to the original URL, userCode, code and message string observations. | hosted_sign_in::notice_keeps_original_code_precedence
pub fn read(params: Option<&Value>) -> Option<SignInFields<'_>> {
    let params = params?;
    let text = |key| params.get(key).and_then(Value::as_str);
    sign_in_fields(text("url"), text("userCode"), text("code"), text("message"))
}

// formal: blocked — Select the original sign-in frame before reading its typed fields. | Serde JSON Value | Pass the exact method and borrowed params to sign_in_frame. | hosted_sign_in::notice_frame_requires_its_exact_method
pub fn from_frame(frame: &Value) -> Option<SignInFields<'_>> {
    let params = sign_in_frame(
        frame.get("method").and_then(Value::as_str),
        frame.get("params"),
    )?;
    read(Some(params))
}

// formal: core — Charge the original storage base and each retained string. | hosted::observation_policy::hosted_observation_storage
pub fn weight(fields: &SignInFields<'_>, base: usize) -> Option<usize> {
    hosted_observation_storage(
        base,
        (
            fields.url.len(),
            fields.code.map_or(0, str::len),
            fields.message.map_or(0, str::len),
        ),
    )
}
