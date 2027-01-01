//! Decode the actual desktop readiness and bounded public refusal fields.
use super::provider_desktop_policy::{
    desktop_boot_route, desktop_diagnostic_body_allowed, desktop_diagnostic_code,
    desktop_ready_route, DesktopBootRoute, DesktopReadyRoute,
};
use cma_runtime_wire::desktop_ownership::wire::{is_failed_desktop_header, DESKTOP_STATE_FAILED};
use serde_json::{Map, Value};

// formal: blocked — Read the original desktop readiness object. | Serde JSON | Preserve the original parsed object or parse refusal. | provider_desktop::actual_readiness_and_redacted_diagnostics
pub fn decode_readiness(body: &[u8]) -> Option<Map<String, Value>> {
    serde_json::from_slice(body).ok()
}

// formal: blocked — Check the actual readiness status and optional exact boot. | Serde JSON | Pass actual absent or malformed fields into desktop_boot_route. | provider_desktop::actual_readiness_and_redacted_diagnostics
pub fn boot_route(readiness: &Map<String, Value>, expected: Option<&str>) -> DesktopBootRoute {
    desktop_boot_route(
        readiness.get("status").and_then(Value::as_str),
        expected,
        readiness.get("boot_id").map(Value::as_str),
    )
}

// formal: blocked — Check the actual desktop readiness status. | Serde JSON | Pass the original absent, malformed or text value to desktop_ready_route. | provider_desktop::actual_readiness_and_redacted_diagnostics
pub fn ready_route(readiness: &Map<String, Value>) -> DesktopReadyRoute {
    desktop_ready_route(readiness.get("desktop").map(Value::as_str))
}

pub struct RuntimeRefusal {
    pub status: Option<u16>,
    pub code: Option<&'static str>,
    pub desktop_state: Option<&'static str>,
    pub retry_after_seconds: Option<u32>,
}

// formal: blocked — Extract only original allowlisted desktop diagnostic fields. | HTTP HeaderMap and Serde JSON | Bound the observed body before decoding and apply the exact code and state rules; no raw text is returned. | provider_desktop::actual_readiness_and_redacted_diagnostics
pub fn redacted_refusal(response: &http::Response<Option<Vec<u8>>>) -> RuntimeRefusal {
    let headers = response.headers();
    let desktop_state = is_failed_desktop_header(headers).then_some(DESKTOP_STATE_FAILED);
    let retry_after_seconds = headers
        .get(http::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    let code = response
        .body()
        .as_deref()
        .filter(|body| desktop_diagnostic_body_allowed(body.len()))
        .and_then(|body| serde_json::from_slice::<Value>(body).ok())
        .and_then(|body| desktop_diagnostic_code(body.get("code").and_then(Value::as_str)));
    RuntimeRefusal {
        status: Some(response.status().as_u16()),
        code,
        desktop_state,
        retry_after_seconds,
    }
}
