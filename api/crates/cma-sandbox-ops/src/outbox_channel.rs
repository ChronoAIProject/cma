//! Delivery of one already-qualified channel-debt effect.

use std::future::Future;

// formal: blocked — Await the first qualified Gateway effect and at most one fresh qualification on a version conflict | outbox_channel::requalifies_only_after_version_conflict
pub async fn deliver_channel<T, E, F>(
    mut deliver: impl FnMut(bool) -> F,
    version_conflict: impl Fn(&E) -> bool,
) -> Result<T, E>
where
    F: Future<Output = Result<T, E>>,
{
    match deliver(false).await {
        Err(error) if version_conflict(&error) => deliver(true).await,
        other => other,
    }
}
