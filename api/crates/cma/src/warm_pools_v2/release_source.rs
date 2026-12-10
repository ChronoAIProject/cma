//! One desired release per lane, read strictly outside storage transactions.
//!
//! The process's released-runtime authority (pointer following or fixed pins)
//! names each lane's image; the deployment's lane defaults supply resources,
//! home policy and the fixed warm target. Both lanes resolve through the same
//! code path.
use std::sync::Arc;

use async_trait::async_trait;
use layer2_core::warm_pool::{LaneRelease, WarmPoolLane, MAX_TARGET_REPLICAS};
use layer3_adapter::agent_sandbox::{NativePoolConfiguration, NativePoolSpec};
use layer3_adapter::{HomeVolumePolicy, ReleasedRuntimeSource, SandboxCapacity};
use tokio::sync::Notify;

use super::ports::{PoolPlanner, PoolTargetRecord, WarmPoolV2Error};

/// The release a lane should serve, planned into its exact pool identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DesiredLaneRelease {
    pub(crate) lane: WarmPoolLane,
    pub(crate) image: String,
    /// The lane's fixed warm target before any operator override.
    pub(crate) target_replicas: u32,
    pub(crate) configuration: NativePoolConfiguration,
    /// `configuration.config_sha256`, the pool's durable identity.
    pub(crate) pool_id: String,
    pub(crate) isolation_profile_sha256: String,
}

impl DesiredLaneRelease {
    /// An operator target recorded on the lane outranks the fixed default.
    pub(crate) fn effective_replicas(&self, lane: &LaneRelease) -> u32 {
        lane.active_operator_replicas
            .unwrap_or(self.target_replicas)
            .min(MAX_TARGET_REPLICAS)
    }

    /// True when `record` serves this desired logical release shape regardless of pool generation.
    pub(crate) fn matches_target(&self, record: &PoolTargetRecord) -> bool {
        self.configuration
            .spec
            .same_logical_shape(&record.configuration.spec)
            && self.configuration.pod_policy == record.configuration.pod_policy
            && self.isolation_profile_sha256 == record.target.isolation_profile_sha256
    }
}

#[async_trait]
pub(crate) trait ReleaseDesiredSource: Send + Sync {
    /// The lane's desired release (generation 0), or `None` when this deployment serves no such lane.
    /// Never called while a storage session is open.
    async fn desired_for_lane(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolV2Error>;

    /// The lane's desired release planned at an explicit pool `generation` (used when an earlier
    /// generation retired and cannot be revived). Never called while a storage session is open.
    async fn desired_for_lane_generation(
        &self,
        lane: WarmPoolLane,
        generation: u64,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolV2Error> {
        if generation == 0 {
            self.desired_for_lane(lane).await
        } else {
            Err(WarmPoolV2Error::Source(
                "release source does not support generational pool planning".into(),
            ))
        }
    }

    /// Refresh any cached external release authority before promoting a ready
    /// candidate so an already-committed pointer move supersedes it instead of
    /// promoting a stale generation. Never called inside a transaction.
    async fn refresh_before_promote(&self) {}

    /// Notified when the released runtime may have changed.
    fn changed(&self) -> Arc<Notify>;
}

/// Resources, home policy and fixed warm target the deployment sets for a lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LaneDefaults {
    pub(crate) capacity: SandboxCapacity,
    pub(crate) home: HomeVolumePolicy,
    pub(crate) replicas: u32,
}

/// Desired releases from the shared released-runtime authority.
pub(crate) struct ReleasedRuntimeDesiredSource {
    released: Arc<dyn ReleasedRuntimeSource>,
    planner: Arc<dyn PoolPlanner>,
    agent: LaneDefaults,
    machine: Option<LaneDefaults>,
    database: Option<mongodb::Database>,
    changed: Arc<Notify>,
}

impl ReleasedRuntimeDesiredSource {
    /// `changed` must be the notifier `released` signals whenever it publishes a different
    /// release, so a durable pointer move wakes the lane controller at once. A source that
    /// never changes, such as fixed pins, may pass one that is never notified.
    pub(crate) fn new(
        released: Arc<dyn ReleasedRuntimeSource>,
        planner: Arc<dyn PoolPlanner>,
        agent: LaneDefaults,
        machine: Option<LaneDefaults>,
        changed: Arc<Notify>,
        database: Option<mongodb::Database>,
    ) -> Self {
        Self {
            released,
            planner,
            agent,
            machine,
            database,
            changed,
        }
    }

    fn defaults(&self, lane: WarmPoolLane) -> Option<&LaneDefaults> {
        match lane {
            WarmPoolLane::Agent => Some(&self.agent),
            WarmPoolLane::Machine => self.machine.as_ref(),
        }
    }
}

#[async_trait]
impl ReleaseDesiredSource for ReleasedRuntimeDesiredSource {
    async fn desired_for_lane(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolV2Error> {
        self.desired_for_lane_generation(lane, 0).await
    }

    async fn desired_for_lane_generation(
        &self,
        lane: WarmPoolLane,
        generation: u64,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolV2Error> {
        let snapshot = self.released.snapshot();
        let image = match lane {
            WarmPoolLane::Agent => Some(snapshot.agent),
            WarmPoolLane::Machine => snapshot.machine,
        };
        let (Some(image), Some(defaults)) = (image, self.defaults(lane)) else {
            return Ok(None);
        };
        if image.is_empty() {
            return Err(WarmPoolV2Error::Source(format!(
                "the {lane} lane has an empty released image"
            )));
        }
        let selected = match &self.database {
            Some(database) => crate::store::warm_pools_v2::selection::read(database, lane)
                .await
                .map_err(|error| WarmPoolV2Error::Store(error.to_string()))?,
            None => None,
        };
        let capacity = selected.map_or(defaults.capacity, |pool| pool.capacity);
        let spec = NativePoolSpec {
            cold_canary: false,
            generation,
            image: layer3_adapter::released_image(image.clone()),
            cpu_millis: capacity.cpu_millis,
            memory_mib: capacity.memory_mib,
            home: defaults.home.clone(),
        };
        let planned = self.planner.plan(&spec)?;
        Ok(Some(DesiredLaneRelease {
            lane,
            image,
            target_replicas: defaults.replicas.min(MAX_TARGET_REPLICAS),
            pool_id: planned.configuration.config_sha256.clone(),
            configuration: planned.configuration,
            isolation_profile_sha256: planned.isolation_profile_sha256,
        }))
    }

    async fn refresh_before_promote(&self) {
        self.released.refresh_after_stale().await;
    }

    fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }
}
