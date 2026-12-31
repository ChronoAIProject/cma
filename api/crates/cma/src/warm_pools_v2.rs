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
pub(crate) mod commit_events;
pub(crate) mod failpoints;
pub(crate) mod metrics;
pub(crate) mod ports;
#[cfg(feature = "qualification-hooks")]
pub(crate) mod qual_ctl;
pub(crate) mod reconciler;
pub(crate) mod release_controller;
pub(crate) mod release_source;
pub(crate) mod scheduler;
pub(crate) mod startup;
pub(crate) mod store_bridge;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::test_pool_configuration;

use std::pin::Pin;

type ProviderAuthority = cma_pools::provider_authority::Authority<
    ports::PoolTargetRecord,
    ports::WarmPoolV2Error,
    crate::telemetry::evidence::Stamp,
>;

use tokio::sync::futures::Notified;
use tokio::sync::Notify;

/// A change waiter registered before a controller pass. `notify_waiters` keeps no permit,
/// so a waiter created after the pass would miss a change that landed while it ran.
pub(crate) struct ArmedWake<'a>(Option<Pin<Box<Notified<'a>>>>);

impl<'a> ArmedWake<'a> {
    /// Register for the next change now; without a notifier the wait never resolves.
    pub(crate) fn arm(notify: Option<&'a Notify>) -> Self {
        Self(notify.map(|notify| {
            let mut notified = Box::pin(notify.notified());
            notified.as_mut().enable();
            notified
        }))
    }

    /// Resolve on the first change since [`Self::arm`], including one already signalled.
    pub(crate) async fn wait(self) {
        match self.0 {
            Some(notified) => notified.await,
            None => std::future::pending().await,
        }
    }
}
