//! Admission effects shared by inbound relay wake hints.

use std::time::Duration;

use axum::{
    body::{to_bytes, Body, Bytes},
    http::{HeaderMap, StatusCode},
};
use tokio::{sync::watch, time::timeout};

use crate::poke_inbound_policy::{poke_refresh, RefreshRefusal};
use crate::provider_tool_policy::{provider_tool_body, provider_tool_single_header};

/// Borrow the single decoded proof header before reading the request body.
// formal: core — Require the first proof value and refuse any duplicate before decoding it. | provider_tool_policy::provider_tool_single_header
pub fn proof_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, StatusCode> {
    let mut values = headers.get_all(name).iter();
    provider_tool_single_header(values.next(), values.next())
        .ok()
        .flatten()
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)
}

/// Read the full bounded body inside the existing inbound deadline.
// formal: core — Keep the complete body only on a successful bounded read and map either refusal to the original status. | provider_tool_policy::provider_tool_body
pub async fn read_body(
    body: Body,
    max_bytes: usize,
    budget: Duration,
) -> Result<Bytes, StatusCode> {
    provider_tool_body(timeout(budget, to_bytes(body, max_bytes)).await)
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)
}

/// Confirm the original sender on a current view, requesting at most one refresh.
// formal: core — Recheck the original sender after placement changes and use the checked availability and membership result. | poke_inbound_policy::poke_refresh
pub async fn confirm_member<V>(
    mut revisions: watch::Receiver<u64>,
    budget: Duration,
    snapshot: impl Fn() -> Option<V>,
    sender_member: impl Fn(&V) -> bool,
    request_refresh: impl FnOnce(),
    ready: impl Fn() -> bool,
    accepting: impl Fn() -> bool,
) -> Result<V, RefreshRefusal> {
    let confirmed = || snapshot().filter(&sender_member);
    if let Some(view) = confirmed() {
        return Ok(view);
    }
    request_refresh();
    let wait = async {
        while revisions.changed().await.is_ok() && ready() {
            if let Some(view) = confirmed() {
                return Some(view);
            }
        }
        None
    };
    let result = timeout(budget, wait).await;
    let ready = ready() && accepting();
    let refreshed = result.ok().flatten();
    let current = ready && refreshed.is_none() && snapshot().is_some();
    poke_refresh(ready, refreshed, current)
}
