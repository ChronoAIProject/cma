//! Qualify the original tagged control reply before the caller can reuse its connection.
use cma_runtime_wire::{runtime_failure::{WireValueError, capacity::RuntimeWorkloadClass}, wire::{RequestFrame, ResponseFrame}};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_control_spec.rs");

// formal: blocked — Decode the actual native response and remove the exact token from public failures. | Serde and Rust string replacement | Apply the checked failure/token gate before redacting the actual code and detail. | provider_binding_control::actual_control_refusal_redacts_only_the_original_token
pub fn decode_native_control_reply(status: http::StatusCode, bytes: &[u8], token: &str) -> Result<ResponseFrame, WireValueError> {
    let mut response = super::provider_http::decode_control_bytes(status, bytes)?;
    let failure = match &mut response { ResponseFrame::Failure(failure) => Some(failure), _ => None };
    if let Some(failure) = fields_to_redact(failure, token.as_bytes().len()) {
        failure.code = failure.code.replace(token, "[redacted]");
        failure.detail = failure.detail.replace(token, "[redacted]");
    }
    Ok(response)
}

// formal: blocked — Select control reserve only for the original cache publication frame. | Wire RequestFrame projection | Pass the exact CacheSkillArchive variant observation into the checked class rule. | provider_binding_control::actual_control_refusal_redacts_only_the_original_token
pub fn request_capacity_class(request: &RequestFrame) -> RuntimeWorkloadClass {
    control_request_class(matches!(request, RequestFrame::CacheSkillArchive(_)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_control_redaction_rule(failure, token_bytes, result)))]
pub fn fields_to_redact<T>(failure: Option<T>, token_bytes: usize) -> Option<T> {
    if token_bytes == 0 { None } else { failure }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_control_class_rule(cache, result)))]
pub fn control_request_class(cache: bool) -> RuntimeWorkloadClass {
    if cache { RuntimeWorkloadClass::Control } else { RuntimeWorkloadClass::Ordinary }
}
