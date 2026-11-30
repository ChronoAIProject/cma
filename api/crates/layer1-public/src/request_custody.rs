//! Preserve the serving generation's request permit across HTTP handoffs.

use std::{future::Future, sync::Arc};

use tokio::sync::OwnedSemaphorePermit;

tokio::task_local! {
    static REQUEST: Arc<OwnedSemaphorePermit>;
}

/// Expose the permit for an admitted request to its protocol handlers.
pub async fn scope<F: Future>(permit: Arc<OwnedSemaphorePermit>, future: F) -> F::Output {
    REQUEST.scope(permit, future).await
}

pub(crate) fn retain() -> Option<Arc<OwnedSemaphorePermit>> {
    REQUEST.try_with(Arc::clone).ok()
}

/// Capture custody before the future is handed off to a separate task.
pub fn hold<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let permit = retain();
    async move {
        match permit {
            Some(permit) => scope(permit, future).await,
            None => future.await,
        }
    }
}
