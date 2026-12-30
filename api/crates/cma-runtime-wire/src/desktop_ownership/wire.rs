mod desktop_header;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wire/desktop_header_exports_spec.rs");

pub const DESKTOP_OWNER_HEADER: &str = "x-cma-desktop-owner";
// The WebSocket client can receive the headers before the error body arrives.
pub const DESKTOP_STATE_HEADER: &str = "x-cma-desktop-state";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_STATE_FAILED: &str = "failed";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_STATE_STARTING: &str = "starting";
pub const DESKTOP_RECEIVER_LEASE_MS: u64 = 10_000;

/// Exact single-header terminal failure marker emitted by the runtime.
// formal: core — Report terminal failure for the exact classified failed state. | HeaderMap boundary | Use the same refusal classifier and pass its result to the terminal check. | desktop_ownership::wire::desktop_header::desktop_header_is_failed
pub fn is_failed_desktop_header(headers: &http::HeaderMap) -> bool {
    desktop_header::desktop_header_is_failed(desktop_refusal_state(headers))
}

// formal: core — Select one state field and recognize only the exact failed and starting bytes. | HeaderMap boundary | Read presence of the first two occurrences and pass only the selected value's unmodified bytes to the classifier. | desktop_ownership::wire::desktop_header::desktop_header_classify
pub fn desktop_refusal_state(headers: &http::HeaderMap) -> Option<&'static str> {
    let mut states = headers.get_all(DESKTOP_STATE_HEADER).iter();
    let first = states.next();
    let repeated = first.is_some() && states.next().is_some();
    let value = desktop_header::desktop_header_single(first, repeated);
    desktop_header::desktop_header_classify(value.map(http::HeaderValue::as_bytes))
}

use super::DesktopOwnership;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopChallengeRequest {
    pub sandbox_id: String,
    pub runtime_id: String,
    /// None starts one new connection; Some renews this exact live session.
    pub previous: Option<DesktopOwnership>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopConfirmation {
    pub ownership: DesktopOwnership,
    pub nonce: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopAcknowledgement {
    pub ownership: DesktopOwnership,
}
