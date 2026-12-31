//! File-preview identity admission and claim header encoding.

use axum::{
    body::{to_bytes, Body},
    extract::{MatchedPath, Request},
    http::HeaderValue,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_identity_spec.rs");

pub const HEADER: &str = "x-cma-file-preview-identity";

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_HEADER_BYTES: usize = 3072;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PREVIEW_ROUTE: &str = "/api/v1/agents/{id}/files/content";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewIntake {
    Strip,
    Continue,
    Read,
    Refuse,
}

// Rule — Only GET on the exact matched preview route carries a file-preview claim.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures preview_route_rule(method, matched, eligible)))]
pub fn preview_route(method: &str, matched: Option<&str>) -> bool {
    method == "GET" && matches!(matched, Some(path) if path == PREVIEW_ROUTE)
}

// Rule — Keep the original browser proof only for an enabled, empty preview request.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures preview_projection_rule(method, matched, enabled, body_len, &proof, &selected)))]
pub fn preview_projection<T>(
    method: &str,
    matched: Option<&str>,
    enabled: bool,
    body_len: usize,
    proof: Option<T>,
) -> Option<T> {
    if enabled && body_len == 0 && preview_route(method, matched) {
        proof
    } else {
        None
    }
}

// Rule — The encoded claim header includes exactly 3072 bytes at its upper limit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures preview_size_rule(bytes, accepted)))]
pub fn preview_size(bytes: usize) -> bool {
    bytes <= MAX_HEADER_BYTES
}

// Rule — Strip an unsigned claim, bypass an absent claim, and read only one bounded header on the exact route.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures preview_intake_rule(peer_proof, first_bytes, duplicate, method, matched, action)))]
pub fn preview_intake(
    peer_proof: bool,
    first_bytes: Option<usize>,
    duplicate: bool,
    method: &str,
    matched: Option<&str>,
) -> PreviewIntake {
    if !peer_proof {
        return PreviewIntake::Strip;
    }
    let Some(bytes) = first_bytes else {
        return PreviewIntake::Continue;
    };
    if preview_route(method, matched) && !duplicate && preview_size(bytes) {
        PreviewIntake::Read
    } else {
        PreviewIntake::Refuse
    }
}

// Rule — Only a successful read of exactly zero bytes may reach peer verification.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures preview_empty_rule(observed_bytes, accepted)))]
pub fn preview_empty(observed_bytes: Option<usize>) -> bool {
    matches!(observed_bytes, Some(0))
}

// Rule — The exact signed sender must be present, undrained and live at the Store's observed time.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures preview_sender_rule(sender, member, expires_at_ms, now_ms, draining, accepted)))]
pub fn preview_sender(
    sender: &str,
    member: &str,
    expires_at_ms: i64,
    now_ms: i64,
    draining: bool,
) -> bool {
    member == sender && expires_at_ms > now_ms && !draining
}

// formal: no decision — Borrow the matched route and exact HTTP method from the same request.
fn route(request: &Request) -> (&str, Option<&str>) {
    (
        request.method().as_str(),
        request
            .extensions()
            .get::<MatchedPath>()
            .map(MatchedPath::as_str),
    )
}

// formal: core — Read the request route and pass the original proof through the checked projection. | file_identity::preview_projection
pub fn projected_proof<T>(
    request: &Request,
    enabled: bool,
    body_len: usize,
    proof: Option<T>,
) -> Option<T> {
    let (method, matched) = route(request);
    preview_projection(method, matched, enabled, body_len, proof)
}

// formal: core — Read the original header's byte length and multiplicity and apply the exact intake decision. | file_identity::preview_intake
pub fn intake(request: &Request, proof_header: &str) -> PreviewIntake {
    let mut headers = request.headers().get_all(HEADER).iter();
    let first_bytes = headers.next().map(HeaderValue::len);
    let (method, matched) = route(request);
    preview_intake(
        request.headers().contains_key(proof_header),
        first_bytes,
        headers.next().is_some(),
        method,
        matched,
    )
}

// formal: core — Qualify the bounded read before the caller takes any peer verification effects. | file_identity::preview_empty
pub async fn read_empty(body: Body) -> Result<(), ()> {
    let read = tokio::time::timeout(Duration::from_secs(2), to_bytes(body, 0)).await;
    let size = crate::provider_tool_policy::provider_tool_body(read)
        .ok()
        .map(|bytes| bytes.len());
    preview_empty(size).then_some(()).ok_or(())
}

// formal: core — Bound the original encoded claim and mark the resulting header sensitive. | file_identity::preview_size
pub fn encode(claim: &impl Serialize) -> Result<HeaderValue, ()> {
    let bytes = serde_json::to_vec(claim).map_err(|_| ())?;
    let value = URL_SAFE_NO_PAD.encode(bytes);
    if !preview_size(value.len()) {
        return Err(());
    }
    let mut value = HeaderValue::from_str(&value).map_err(|_| ())?;
    value.set_sensitive(true);
    Ok(value)
}

// formal: core — Decode the exact header before returning the original JSON claim on success. | handoff_recovery::recovery_response
pub fn decode<T: DeserializeOwned>(header: &HeaderValue) -> Option<T> {
    use crate::handoff_recovery::recovery_response;

    let bytes = recovery_response(URL_SAFE_NO_PAD.decode(header.as_bytes()))?;
    recovery_response(serde_json::from_slice(&bytes))
}
