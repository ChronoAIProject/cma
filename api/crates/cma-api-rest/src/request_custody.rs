//! Preserve the serving generation's request permit across HTTP handoffs.

use std::{future::Future, sync::Arc};

use tokio::sync::{watch, OwnedSemaphorePermit};

use crate::identity_custody::{request_handoff, RequestHandoff};

tokio::task_local! {
    static REQUEST: Arc<OwnedSemaphorePermit>;
    static DRAIN: watch::Receiver<bool>;
}

/// Expose the permit for an admitted request to its protocol handlers.
pub async fn scope<F: Future>(permit: Arc<OwnedSemaphorePermit>, future: F) -> F::Output {
    REQUEST.scope(permit, future).await
}

/// Expose both the request permit and generation drain signal to protocol handlers.
pub async fn scope_with_drain<F: Future>(
    permit: Arc<OwnedSemaphorePermit>,
    drain: watch::Receiver<bool>,
    future: F,
) -> F::Output {
    REQUEST.scope(permit, DRAIN.scope(drain, future)).await
}

pub fn retain() -> Option<Arc<OwnedSemaphorePermit>> {
    REQUEST.try_with(Arc::clone).ok()
}

/// Capture the current generation's drain signal before handing off a stream.
pub fn drain() -> Option<watch::Receiver<bool>> {
    DRAIN.try_with(Clone::clone).ok()
}

/// Capture custody before the future is handed off to a separate task.
// formal: core — Preserve the captured observations and apply the proved custody scope. | Tokio task-local lookup and Future | identity_custody::request_handoff
pub fn hold<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let permit = retain();
    let drain = drain();
    async move {
        match request_handoff(permit, drain) {
            RequestHandoff::ScopedWithDrain(permit, drain) => {
                scope_with_drain(permit, drain, future).await
            }
            RequestHandoff::Scoped(permit) => scope(permit, future).await,
            RequestHandoff::Unscoped(_drain) => future.await,
        }
    }
}
