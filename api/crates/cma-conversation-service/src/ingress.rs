//! Preserve signed wire credentials across authentication that consumes them.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ingress_spec.rs");

// Rule — One proof of at most 4096 bytes can classify the hop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures eligible_proof_rule(count, length, result)))]
pub fn eligible_proof(count: usize, length: usize) -> bool {
    count == 1 && length <= 4096
}

// Rule — Only a request without a proof may carry the local preview identity reuse marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preview_reuse_rule(proof_count, result)))]
pub fn preview_reuse(proof_count: usize) -> bool {
    proof_count == 0
}

// Rule — Retain the existing byte reservation only for an authenticated ordinary or mixed-run arrival.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preserve_body_budget_rule(signed, mixed, observation, result)))]
pub fn preserve_body_budget(signed: bool, mixed: bool, observation: bool) -> bool {
    signed && (mixed || !observation)
}

// Rule — An uncharged mixed run falls through to the ordinary budget refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refused_observer_rule(mixed, observation, result)))]
pub fn refused_observer(mixed: bool, observation: bool) -> bool {
    observation && !mixed
}

use crate::body_intake;
use axum::{
    body::{Body, Bytes},
    extract::Request,
    http::{request::Parts, HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

#[derive(Clone)]
struct WireHeaders(HeaderMap);

#[derive(Clone)]
pub struct RefusedBody(pub bool);

// formal: core — Preserve the preview marker only on arrivals without a relay proof. | ingress::preview_reuse
pub async fn file_preview_identity<T: Clone + Send + Sync + 'static>(
    mut request: Request,
    next: Next,
    proof_header: &'static str,
    marker: T,
) -> Response {
    if preview_reuse(request.headers().get_all(proof_header).iter().count()) {
        request.extensions_mut().insert(marker);
    }
    next.run(request).await
}

// formal: no decision — Ask the transport for its existing forwarded header set and retain the wire order of duplicates.
pub async fn capture(mut request: Request, next: Next, forwarded: fn(&str) -> bool) -> Response {
    let mut headers = HeaderMap::new();
    for (name, value) in request
        .headers()
        .iter()
        .filter(|(name, _)| forwarded(name.as_str()))
    {
        headers.append(name, value.clone());
    }
    request.extensions_mut().insert(WireHeaders(headers));
    next.run(request).await
}

// formal: no decision — Read the saved wire map or the original transport map when capture has not run.
pub fn headers(request: &Request) -> &HeaderMap {
    request
        .extensions()
        .get::<WireHeaders>()
        .map_or_else(|| request.headers(), |wire| &wire.0)
}

// formal: core — The existing HTTP verifier observes the buffered request and supplies the signed-hop result. | ingress::preserve_body_budget
pub async fn classify_audit_hop<'a>(
    mut request: Request,
    proof_header: &'static str,
    route: impl FnOnce(&Request) -> (bool, usize, &'a Arc<Semaphore>, bool),
    verify: impl FnOnce(&str, &Parts, &Bytes) -> bool,
) -> Result<(Request, bool), StatusCode> {
    let proofs = request.headers().get_all(proof_header);
    let count = proofs.iter().take(2).count();
    let Some(proof) = proofs
        .iter()
        .next()
        .filter(|value| eligible_proof(count, value.len()))
        .cloned()
    else {
        return Ok((request, false));
    };
    let (mixed, body_limit, intake, observation) = route(&request);
    let Ok(budget) = body_intake::reserve(intake, request.body(), body_limit) else {
        // Unverified arrivals stay public and receive the original typed capacity response.
        request
            .extensions_mut()
            .insert(RefusedBody(refused_observer(mixed, observation)));
        return Ok((request, false));
    };
    let (mut parts, body) = request.into_parts();
    let (bytes, buffered) = body_intake::collect(body, budget).await?;
    let signed = proof
        .to_str()
        .is_ok_and(|value| verify(value, &parts, &bytes));
    if preserve_body_budget(signed, mixed, observation) {
        parts
            .extensions
            .insert(body_intake::VerifiedBodyBudget::new(Arc::new(buffered)));
    }
    Ok((Request::from_parts(parts, Body::from(bytes)), signed))
}
