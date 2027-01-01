//! Resolve one authorized queued cancellation locally before forwarding it to the current owner.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_cancellation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancellationStep {
    Final,
    NoCapacity,
    ResolveOwner,
}

// Rule — One to 256 ASCII letters, digits, underscores or hyphens identify the path Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_component_rule(id, result)))]
pub fn agent_component(id: &[u8]) -> bool {
    if id.is_empty() || id.len() > 256 {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= id@.len() <= 256, position <= id@.len(),
            forall|j: int| 0 <= j < position ==> agent_octet(#[trigger] id@[j]),
        decreases id@.len() - position,
    ))]
    while position < id.len() {
        let byte = id[position];
        if !((b'0' <= byte && byte <= b'9')
            || (b'A' <= byte && byte <= b'Z')
            || (b'a' <= byte && byte <= b'z')
            || byte == b'_'
            || byte == b'-')
        {
            return false;
        }
        position += 1;
    }
    true
}

// Rule — Only POST to the exact Agent cancellation path with a nonempty opaque response component and no trailing segment can be routed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_path_rule(method, collection, response, operation, extra, result)))]
pub fn operation_path(
    method: &str,
    collection: &str,
    response: &str,
    operation: &str,
    extra: Option<&str>,
) -> bool {
    method == "POST"
        && collection == "responses"
        && !response.is_empty()
        && operation == "queued-cancellation"
        && extra.is_none()
}

// Rule — Repeat locally only if the resolved owner names this exact manager instance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_retry_rule(instance, owner, result)))]
pub fn local_retry(instance: &str, owner: &str) -> bool {
    instance == owner
}

// Rule — A local completion wins without a buffer. Otherwise one owner lookup requires the retained original bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_step_rule(needs_owner, buffered, result)))]
pub fn cancellation_step(needs_owner: bool, buffered: bool) -> CancellationStep {
    if !needs_owner {
        CancellationStep::Final
    } else if buffered {
        CancellationStep::ResolveOwner
    } else {
        CancellationStep::NoCapacity
    }
}

use crate::body_intake;
use axum::{
    body::Body,
    extract::Request,
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use layer2_core::AgentId;
use std::{future::Future, sync::Arc};
use tokio::sync::Semaphore;

/// The entry manager owns the existing charge and the final audit event.
#[derive(Clone)]
pub struct Charged;

/// Defer activity reporting until the serving owner has been resolved.
#[derive(Clone)]
pub struct DeferQueuedCancellationActivity;

// formal: core — Project the matched Agent text into the existing typed identity. | queued_cancellation::agent_component
pub fn agent_id(request: &Request) -> Option<AgentId> {
    path_agent(request.uri().path(), request.method()).map(|id| AgentId(id.into()))
}

// formal: core — Decode path components without normalizing escapes and dispatch on the raw method, identifiers and trailer. | queued_cancellation::operation_path
pub fn path_agent<'a>(path: &'a str, method: &Method) -> Option<&'a str> {
    let mut parts = path.strip_prefix("/api/v2/agents/")?.split('/');
    let id = parts.next()?;
    if !agent_component(id.as_bytes()) {
        return None;
    }
    let collection = parts.next()?;
    let response = parts.next()?;
    let operation = parts.next()?;
    operation_path(
        method.as_str(),
        collection,
        response,
        operation,
        parts.next(),
    )
    .then_some(id)
}

/// Local effects supplied by the serving relay without a dependency on the binary.
pub trait CancellationRelay: Sync {
    type Permit: Send;
    type Destination: Send;
    type Pending: Send;

    fn needs_owner(response: &Response) -> bool;
    fn take_pending(response: &mut Response) -> Option<Self::Pending>;
    fn record(pending: Self::Pending, status: StatusCode) -> impl Future<Output = ()> + Send;
    fn capacity_refusal() -> Response;
    fn unavailable() -> Response;
    fn take_control(&self) -> impl Future<Output = Result<Self::Permit, ()>> + Send;
    fn destination(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Self::Destination, ()>> + Send;
    fn instance(&self) -> &str;
    fn owner(destination: &Self::Destination) -> &str;
    fn local(
        destination: Self::Destination,
        retry: Request,
        next: Next,
        permit: Self::Permit,
    ) -> impl Future<Output = Response> + Send;
    fn peer(
        &self,
        destination: Self::Destination,
        retry: Request,
        bytes: &[u8],
        permit: Self::Permit,
    ) -> impl Future<Output = Response> + Send;
}

// formal: core — Reserve and buffer at most once, forward only a typed owner response, and finish the original activity. | queued_cancellation::cancellation_step
pub async fn try_local<R: CancellationRelay>(
    relay: &R,
    id: &AgentId,
    mut request: Request,
    next: Next,
    intake: &Arc<Semaphore>,
    limit: usize,
) -> Response {
    request
        .extensions_mut()
        .insert(DeferQueuedCancellationActivity);
    let Ok(budget) = body_intake::reserve(intake, request.body(), limit) else {
        let mut local = next.run(request).await;
        if cancellation_step(R::needs_owner(&local), false) == CancellationStep::Final {
            return local;
        }
        let response = R::capacity_refusal();
        if let Some(activity) = R::take_pending(&mut local) {
            R::record(activity, response.status()).await;
        }
        return response;
    };
    let (parts, body) = request.into_parts();
    let Ok((bytes, _budget)) = body_intake::collect(body, budget).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let local = Request::from_parts(parts.clone(), Body::from(bytes.clone()));
    let mut response = next.clone().run(local).await;
    if cancellation_step(R::needs_owner(&response), true) == CancellationStep::Final {
        return response;
    }
    let activity = R::take_pending(&mut response);
    let retry = Request::from_parts(parts, Body::from(bytes.clone()));
    let response = forward_to_owner(relay, id, retry, &bytes, next).await;
    if let Some(activity) = activity {
        R::record(activity, response.status()).await;
    }
    response
}

// formal: core — Acquire the control permit before looking up the owner and retry only on the exact local instance. | queued_cancellation::local_retry
async fn forward_to_owner<R: CancellationRelay>(
    relay: &R,
    id: &AgentId,
    mut retry: Request,
    bytes: &[u8],
    next: Next,
) -> Response {
    let Ok(permit) = relay.take_control().await else {
        return R::capacity_refusal();
    };
    let Ok(destination) = relay.destination(id).await else {
        return R::unavailable();
    };
    if local_retry(relay.instance(), R::owner(&destination)) {
        retry.extensions_mut().insert(Charged);
        return R::local(destination, retry, next, permit).await;
    }
    relay.peer(destination, retry, bytes, permit).await
}
