//! Bound public stream admission before dispatch and retain reservations through body completion.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("public_streams_spec.rs");

// Rule — A zero capacity disables this budget. Any positive capacity installs a common semaphore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_limit_rule(limit, result)))]
pub fn bounded_limit(limit: usize) -> bool {
    limit > 0
}

// Rule — Only the four event templates for GET or HEAD and the four execution templates for POST consume a slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_stream_rule(method, template, result)))]
pub fn charge_stream(method: &str, template: Option<&str>) -> bool {
    let Some(path) = template else {
        return false;
    };
    if method == "POST" {
        path == "/api/v1/agui/run"
            || path == "/api/v1/responses"
            || path == "/api/v2/responses"
            || path == "/api/v2/agents/{agent_id}/responses"
    } else if method == "GET" || method == "HEAD" {
        path == "/api/v1/agui/events"
            || path == "/api/v1/agui/launches/{id}/events"
            || path == "/api/v2/agents/{agent_id}/events"
            || path == "/api/v2/responses/{response_id}/events"
    } else {
        false
    }
}

// Rule — Only a successful data or trailer frame keeps the reservation available to the next poll.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continue_frames_rule(success, state, result)))]
pub fn continue_frames<T>(success: bool, state: T) -> Option<T> {
    if success {
        Some(state)
    } else {
        None
    }
}

// Rule — Preserve a data or trailer frame and its stream state. Return an
// original frame error without that state, and end when no frame was received.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_frame_rule(frame, state, result)))]
pub fn retained_frame<F, E, S>(
    frame: Option<Result<F, E>>,
    state: S,
) -> Option<(Result<F, E>, Option<S>)> {
    let frame = frame?;
    let state = continue_frames(frame.is_ok(), state);
    Some((frame, state))
}

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{MatchedPath, Request, State},
    middleware::Next,
    response::Response,
};
use futures_util::{stream, Stream, StreamExt};
use http_body_util::{BodyStream, StreamBody};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

pub struct StreamBudget {
    slots: Option<Arc<Semaphore>>,
    refused: fn() -> Response,
}

impl StreamBudget {
    // formal: core — Allocate a shared semaphore only for a configured nonzero budget. | public_streams::bounded_limit
    pub fn new(limit: usize, refused: fn() -> Response) -> Arc<Self> {
        Arc::new(Self {
            slots: bounded_limit(limit).then(|| Arc::new(Semaphore::new(limit))),
            refused,
        })
    }

    // formal: no decision — Project a snapshot of remaining permits from Tokio for the active pool.
    pub fn available(&self) -> Option<usize> {
        self.slots.as_ref().map(|slots| slots.available_permits())
    }

    // formal: no decision — Preserve both the absence of a pool and the result of Tokio's nonblocking acquisition.
    pub fn reserve(&self) -> Option<Result<ObservedPermit, TryAcquireError>> {
        self.slots
            .as_ref()
            .map(|pool| pool.clone().try_acquire_owned().map(ObservedPermit::new))
    }
}

// formal: core — Read the router template before admission and hold its acquired permit across the handler await. | public_streams::charge_stream
pub async fn enforce(
    State(budget): State<Arc<StreamBudget>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    if !charge_stream(request.method().as_str(), path) {
        return next.run(request).await;
    }
    let Some(reservation) = budget.reserve() else {
        return next.run(request).await;
    };
    let Ok(permit) = reservation else {
        metrics::counter!("cma_public_stream_refusals_total", "reason" => "capacity").increment(1);
        return (budget.refused)();
    };
    // Acquired before body parsing, history projection or command admission.
    // Cancellation or panic before headers drops the permit with this future.
    let response = next.run(request).await;
    let (parts, body) = response.into_parts();
    Response::from_parts(parts, retain(body, permit))
}

pub struct ObservedPermit(OwnedSemaphorePermit);

impl ObservedPermit {
    // formal: no decision — Register the acquired permit with the active and cumulative stream counters.
    fn new(permit: OwnedSemaphorePermit) -> Self {
        metrics::gauge!("cma_public_stream_admission_in_use").increment(1.);
        metrics::counter!("cma_public_stream_admissions_total").increment(1);
        Self(permit)
    }
}

impl Drop for ObservedPermit {
    // formal: no decision — Decrement the gauge once when the owned permit leaves the stream.
    fn drop(&mut self) {
        let _ = &self.0;
        metrics::gauge!("cma_public_stream_admission_in_use").decrement(1.);
    }
}

// formal: no decision — Bind the original body and permit to the response stream's first poll.
pub fn retain(body: Body, permit: ObservedPermit) -> Body {
    let frames = stream::unfold(Some((BodyStream::new(body), permit)), next_retained_frame);
    Body::new(StreamBody::new(frames))
}

type RetainedState<S> = Option<(S, ObservedPermit)>;

// formal: core — Retain the original stream and permit only after a successful frame. | public_streams::retained_frame
async fn next_retained_frame<S, F, E>(
    state: RetainedState<S>,
) -> Option<(Result<F, E>, RetainedState<S>)>
where
    S: Stream<Item = Result<F, E>> + Unpin,
{
    let (mut body, permit) = state?;
    let frame = body.next().await;
    retained_frame(frame, (body, permit))
}
