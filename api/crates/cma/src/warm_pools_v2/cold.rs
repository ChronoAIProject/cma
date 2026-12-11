//! On-demand cold pools for custom image or resource shapes (`PoolOp 3`).
//!
//! A creation that names a shape no warm pool serves records a zero-replica
//! cold target, wakes the target's shard owner and waits, within its own
//! deadline, for the provider to observe the pool and the owner to activate
//! it. The pool drains itself after its idle TTL.
use std::sync::Arc;
use std::time::Duration;

use layer2_core::warm_pool::{
    pool_shard_id, WarmPoolLane, WarmPoolStatus, DEFAULT_COLD_IDLE_TTL_MS,
};
use layer3_adapter::agent_sandbox::NativePoolSpec;
use tokio::time::Instant;

use super::ports::{
    ColdTargetRequest, PoolControl, PoolPlanner, PoolStore, PoolTargetRecord, PoolWake,
    ShardOwnership, WarmPoolV2Error,
};
use super::ArmedWake;

/// Re-read the durable status at this interval once the provider observes the pool.
const ACTIVATION_RECHECK: Duration = Duration::from_millis(25);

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
    pub(crate) async fn ensure(
        &self,
        spec: &NativePoolSpec,
        lane: WarmPoolLane,
        member: &str,
        now_ms: i64,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        const MAX_COLD_GENERATIONS: u64 = 1024;
        let mut planned = self.planner.plan(spec)?;
        let start_generation = spec.generation;
        for offset in 0..MAX_COLD_GENERATIONS {
            if offset > 0 {
                let generation = start_generation.checked_add(offset).ok_or_else(|| {
                    WarmPoolV2Error::Source("exhausted cold pool generations".into())
                })?;
                planned = self.planner.plan(&spec.with_generation(generation))?;
            }
            match self
                .store
                .pool_target(&planned.configuration.config_sha256)
                .await?
            {
                Some(existing)
                    if existing.target.mode
                        != layer2_core::warm_pool::WarmPoolMode::OnDemandCold
                        || existing.target.lane() != lane
                        || existing.target.status == WarmPoolStatus::Retired =>
                {
                    if offset + 1 == MAX_COLD_GENERATIONS {
                        return Err(WarmPoolV2Error::Source(
                            "exhausted cold pool generations".into(),
                        ));
                    }
                    continue;
                }
                _ => break,
            }
        }
        let pool_id = planned.configuration.config_sha256.as_str();
        let owner_member = self
            .shards
            .as_ref()
            .and_then(|shards| shards.owner_of(pool_shard_id(pool_id)))
            .unwrap_or_else(|| member.to_owned());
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
        if record.target.status != WarmPoolStatus::Active {
            self.wake.pool_committed(&record.target.pool_id);
        }
        Ok(record)
    }

    /// Wait until the pool is active and observed, or `deadline` passes.
    pub(crate) async fn await_active(
        &self,
        pool_id: &str,
        deadline: Instant,
    ) -> Result<bool, WarmPoolV2Error> {
        let changed = self.control.changed();
        loop {
            // Armed before the read, so a watch delta that lands after it still wakes the wait.
            let provider = ArmedWake::arm(changed.as_deref());
            let observed = self
                .control
                .observe(pool_id)
                .is_some_and(|observed| observed.observed && !observed.deleting);
            if observed {
                let active = self
                    .store
                    .pool_target(pool_id)
                    .await?
                    .is_some_and(|record| record.target.status == WarmPoolStatus::Active);
                if active {
                    return Ok(true);
                }
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            // Activation is a durable edge with no provider event; recheck it briefly.
            let wake_at = if observed {
                deadline.min(Instant::now() + ACTIVATION_RECHECK)
            } else {
                deadline
            };
            tokio::select! {
                () = provider.wait() => {}
                () = tokio::time::sleep_until(wake_at) => {}
            }
        }
    }
}
