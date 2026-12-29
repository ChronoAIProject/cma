//! The observation relay retains admission through EOF or disconnect. Each
//! personal fallback read uses the remaining time on its original deadline.
use std::future::Future;
use tokio::time::Instant;

pub(crate) async fn read<F: Future>(
    recovering: bool,
    deadline: Instant,
    operation: F,
) -> Option<F::Output> {
    if !recovering {
        return Some(operation.await);
    }
    if Instant::now() >= deadline {
        return None;
    }
    let output = tokio::time::timeout_at(deadline, operation).await.ok()?;
    (Instant::now() < deadline).then_some(output)
}
