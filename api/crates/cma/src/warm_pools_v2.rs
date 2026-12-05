//! Warm Pool v2 controllers: single-track lane releases, shard-filtered pool
//! target reconciliation, on-demand cold pools, operator administration and
//! startup that never holds readiness on pool capacity.
//!
//! Controllers reach durable state, the provider's watch cache, post-commit
//! wakeups and shard placement only through the seams in [`ports`].
pub(crate) mod admin_service;
mod admin_view;
pub(crate) mod bridge;
pub(crate) mod cold;
pub(crate) mod failpoints;
pub(crate) mod metrics;
pub(crate) mod ports;
pub(crate) mod reconciler;
pub(crate) mod release_controller;
pub(crate) mod release_source;
pub(crate) mod scheduler;
pub(crate) mod startup;
pub(crate) mod store_bridge;

#[cfg(test)]
mod tests;

use tokio::sync::Notify;

/// Wait on an optional notifier; without one, never resolve.
async fn wait_for(notify: Option<&Notify>) {
    match notify {
        Some(notify) => notify.notified().await,
        None => std::future::pending().await,
    }
}
