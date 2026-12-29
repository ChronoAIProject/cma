//! Preserve the serving generation's request permit across HTTP handoffs.

use std::{future::Future, sync::Arc};

use tokio::sync::{watch, OwnedSemaphorePermit};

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

pub(crate) fn retain() -> Option<Arc<OwnedSemaphorePermit>> {
    REQUEST.try_with(Arc::clone).ok()
}

/// Capture the current generation's drain signal before handing off a stream.
pub fn drain() -> Option<watch::Receiver<bool>> {
    DRAIN.try_with(Clone::clone).ok()
}

/// Capture custody before the future is handed off to a separate task.
pub fn hold<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let permit = retain();
    let drain = drain();
    async move {
        match (permit, drain) {
            (Some(permit), Some(drain)) => scope_with_drain(permit, drain, future).await,
            (Some(permit), None) => scope(permit, future).await,
            (None, _) => future.await,
        }
    }
}
