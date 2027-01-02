//! On-demand cold pools for custom image or resource shapes (`PoolOp 3`).
//!
//! A creation that names a shape no warm pool serves records a zero-replica
//! cold target, wakes the target's shard owner and waits, within its own
//! deadline, for the provider to observe the pool and the owner to activate
//! it. The pool drains itself after its idle TTL.
use std::sync::Arc;

use cma_pools::{
    cold_generation::{cold_generation_step, ColdGenerationStep},
    cold_provision::{cold_provision_owner, cold_target_needs_wake},
};
use layer2_core::warm_pool::{
    pool_shard_id, WarmPoolLane, DEFAULT_COLD_IDLE_TTL_MS,
};
use layer3_adapter::agent_sandbox::NativePoolSpec;
use tokio::time::Instant;

use super::ports::{
    ColdTargetRequest, PoolControl, PoolPlanner, PoolStore, PoolTargetRecord, PoolWake,
    ShardOwnership, WarmPoolV2Error,
};

pub(crate) struct ColdPools {
    store: Arc<dyn PoolStore>,
    control: Arc<dyn PoolControl>,
    planner: Arc<dyn PoolPlanner>,
    wake: Arc<dyn PoolWake>,
    shards: Option<Arc<dyn ShardOwnership>>,
}

impl ColdPools {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        control: Arc<dyn PoolControl>,
        planner: Arc<dyn PoolPlanner>,
        wake: Arc<dyn PoolWake>,
    ) -> Self {
        Self {
            store,
            control,
            planner,
            wake,
            shards: None,
        }
    }

    pub(crate) fn with_shards(mut self, shards: Arc<dyn ShardOwnership>) -> Self {
        self.shards = Some(shards);
        self
    }

    /// Record the shape's cold target and wake its owner unless it already serves.
    // formal: blocked — Resolve the first accepted cold shape and wake its owner when needed. | provider and store ports | cold_generation_step decides from the actual stored candidate and unchanged provider generation. cold_provision_owner uses the live shard lookup and cold_target_needs_wake checks the returned status after the store call. | warm_pools_v2::tests::reconciler_tests::an_on_demand_cold_pool_serves_then_drains_after_its_idle_ttl_and_retires
    pub(crate) async fn ensure(
        &self,
        spec: &NativePoolSpec,
        lane: WarmPoolLane,
        member: &str,
        now_ms: i64,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        let mut planned = self.planner.plan(spec)?;
        let mut generation = spec.generation;
        let mut observed_count = 1;
        loop {
            let existing = self
                .store
                .pool_target(&planned.configuration.config_sha256)
                .await?;
            match cold_generation_step(
                existing.as_ref().map(|record| &record.target),
                lane,
                generation,
                observed_count,
            ) {
                ColdGenerationStep::UseCurrent => break,
                ColdGenerationStep::Advance(next) => {
                    generation = next;
                    observed_count += 1;
                    planned = self.planner.plan(&spec.with_generation(generation))?;
                }
                ColdGenerationStep::Exhausted => {
                    return Err(WarmPoolV2Error::Source(
                        "exhausted cold pool generations".into(),
                    ));
                }
            }
        }
        let pool_id = planned.configuration.config_sha256.as_str();
        let owner = self
            .shards
            .as_ref()
            .and_then(|shards| shards.owner_of(pool_shard_id(pool_id)));
        let owner_member = cold_provision_owner(owner, member);
        let record = self
            .store
            .ensure_cold_target(&ColdTargetRequest {
                pool_id,
                lane,
                configuration: &planned.configuration,
                isolation_profile_sha256: &planned.isolation_profile_sha256,
                idle_ttl_ms: DEFAULT_COLD_IDLE_TTL_MS,
                owner_member: &owner_member,
                now_ms,
            })
            .await?;
        if cold_target_needs_wake(record.target.status) {
            self.wake.pool_committed(&record.target.pool_id);
        }
        Ok(record)
    }

    /// Accept an observed Active pool, including on the final check at the wait deadline.
    // formal: blocked — Check the actual target's provider and durable Active status, including the final observation. | Tokio and provider/store ports | await_cold_activation preserves the exact observation, target ID and original store error. | warm_pools_v2::tests::wake_tests::a_cold_pool_observed_while_its_creation_reads_it_is_served_before_its_deadline
    pub(crate) async fn await_active(
        &self,
        pool_id: &str,
        deadline: Instant,
    ) -> Result<bool, WarmPoolV2Error> {
        let changed = self.control.changed();
        cma_pools::cold_activation::await_cold_activation(
            changed.as_deref(),
            deadline,
            || self.control.observe(pool_id).map(|observation| {
                cma_pools::cold_activation_policy::ColdProviderObservation {
                    observed: observation.observed,
                    deleting: observation.deleting,
                }
            }),
            || async {
                self.store.pool_target(pool_id).await.map(|record| {
                    record.map(|record| record.target.status)
                })
            },
        )
        .await
    }
}
