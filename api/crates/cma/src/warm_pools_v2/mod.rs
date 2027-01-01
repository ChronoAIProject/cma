//! Warm Pool v2 controllers: single-track lane releases, shard-filtered pool
//! target reconciliation, on-demand cold pools, operator administration and
//! startup that never holds readiness on pool capacity.
//!
//! Controllers reach durable state, the provider's watch cache, post-commit
//! wakeups and shard placement only through the seams in [`ports`].
pub(crate) mod admin_service;
pub(crate) mod bridge;
pub(crate) mod cold;
pub(crate) mod commit_events;
pub(crate) mod failpoints;
pub(crate) mod metrics {
    pub(crate) use cma_pools::{
        metrics::{
            candidate_timeout, configure_txn_buckets, controller_step, initialize, prepared_pass,
            prepared_read, record_target, timed_txn,
        },
        PreparedPassCause,
    };
    #[cfg(test)]
    pub(crate) use cma_pools::metrics::{txn, LANE_RELEASE_STEPS, POOL_TARGET_STEPS};
}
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

type ProviderAuthority = cma_pools::provider_authority::Authority<
    ports::PoolTargetRecord,
    ports::WarmPoolV2Error,
    crate::telemetry::evidence::Stamp,
>;

use cma_pools::armed_wake::ArmedWake;
