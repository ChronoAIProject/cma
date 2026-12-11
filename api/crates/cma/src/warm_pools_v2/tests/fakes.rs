//! Provider, wakeup, placement, planner and release fakes plus fixtures.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use layer2_core::warm_pool::{
    pool_shard_id, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolConfiguration, NativePoolPodPolicy, NativePoolSpec,
    PoolReconcileTrace, PoolWriteDecision, ProviderWrite,
};
use layer3_adapter::{HomeVolumePolicy, RuntimeImage};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use super::super::admin_service::WarmPoolV2Administration;
use super::super::ports::{
    OwnedShards, PlannedPool, PoolControl, PoolControlError, PoolObservation, PoolPlanner,
    PoolReconcile, PoolRemoval, PoolTargetRecord, PoolWake, ShardOwnership, WarmPoolV2Error,
};
use super::super::reconciler::PoolTargetReconciler;
use super::super::release_controller::LaneReleaseController;
use super::super::release_source::{DesiredLaneRelease, ReleaseCapacity, ReleaseDesiredSource};
use super::super::scheduler::ReconcileScheduler;
use super::fake_store::{record_for, FakeStore};

pub(super) const MEMBER: &str = "cma-0";

pub(super) fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub(super) fn isolation() -> String {
    digest("static-isolation-profile")
}

pub(super) fn image(lane: WarmPoolLane, version: u32) -> String {
    format!(
        "registry.invalid/cma-{lane}@sha256:{}",
        digest(&format!("{lane}-{version}"))
    )
}

pub(super) fn spec(image: &str, cpu_millis: u32, memory_mib: u32) -> NativePoolSpec {
    NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: RuntimeImage {
            uri: image.into(),
            labels: Default::default(),
        },
        cpu_millis,
        memory_mib,
        home: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "premium-rwo".into(),
            capacity_gib: 20,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
    }
}

pub(super) fn configuration(spec: NativePoolSpec) -> NativePoolConfiguration {
    let config_sha256 = if spec.generation == 0 {
        digest(&format!(
            "{}|{}|{}",
            spec.image.uri, spec.cpu_millis, spec.memory_mib
        ))
    } else {
        digest(&format!(
            "{}|{}|{}|gen:{}",
            spec.image.uri, spec.cpu_millis, spec.memory_mib, spec.generation
        ))
    };
    NativePoolConfiguration {
        spec,
        pod_policy: NativePoolPodPolicy {
            runtime_class: None,
            service_account: "cma-sandbox".into(),
            image_pull_secrets: Vec::new(),
            template_network_policy: None,
            fs_group_change_policy: None,
        },
        namespace: "cma-test".into(),
        deployment: "cma-test".into(),
        config_sha256,
    }
}

pub(super) fn binding(configuration: &NativePoolConfiguration) -> NativePoolBinding {
    let short = &configuration.config_sha256[..12];
    NativePoolBinding {
        spec: configuration.spec.clone(),
        pod_policy: configuration.pod_policy.clone(),
        name: format!("cma-pool-{short}"),
        uid: format!("pool-uid-{short}"),
        template_name: format!("cma-template-{short}"),
        template_uid: format!("template-uid-{short}"),
        config_sha256: configuration.config_sha256.clone(),
    }
}

/// A bound target of `lane` release `version` in `status`.
pub(super) fn target(
    lane: WarmPoolLane,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    version: u32,
    replicas: u32,
) -> PoolTargetRecord {
    let configuration = configuration(spec(&image(lane, version), 1000, 1024));
    let pool_id = configuration.config_sha256.clone();
    let mut record = record_for(
        WarmPoolTarget {
            pool_id: pool_id.clone(),
            shard_id: pool_shard_id(&pool_id),
            lane_machine: lane.is_machine(),
            mode,
            status,
            isolation_profile_sha256: isolation(),
            target_replicas: replicas,
            operator_replicas: None,
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: 0,
            idle_ttl_ms: None,
            op_lease: None,
        },
        configuration.clone(),
    );
    record.binding = Some(binding(&configuration));
    record
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProviderPool {
    pub(super) binding: Option<NativePoolBinding>,
    pub(super) desired: u32,
    pub(super) ready: u32,
    pub(super) op_fence: u64,
    pub(super) deleting: bool,
}

#[derive(Default)]
pub(super) struct ControlState {
    pub(super) pools: HashMap<String, ProviderPool>,
    pub(super) templates: HashSet<String>,
    pub(super) reconciles: usize,
    pub(super) retires: usize,
    pub(super) unavailable: Option<String>,
    pub(super) sync_delay: Option<Duration>,
    /// Holds the next reconcile once, after its admission and before any
    /// provider mutation.
    pub(super) gate: Option<Gate>,
    /// Sends this create, which never gets an answer, and creates nothing.
    pub(super) unanswered: Option<ProviderWrite>,
}

/// A one-time hold inside a provider reconcile.
#[derive(Clone, Default)]
pub(super) struct Gate {
    pub(super) reached: Arc<Notify>,
    pub(super) release: Arc<Notify>,
}

/// A provider that refuses stale fences and removes a pool, then its template.
#[derive(Default)]
pub(super) struct FakeControl {
    state: Mutex<ControlState>,
    changed: Arc<Notify>,
}

impl FakeControl {
    pub(super) fn state(&self) -> MutexGuard<'_, ControlState> {
        self.state.lock().unwrap()
    }

    pub(super) fn provide(&self, pool_id: &str, desired: u32, ready: u32) {
        let mut state = self.state();
        state.pools.insert(
            pool_id.into(),
            ProviderPool {
                desired,
                ready,
                ..ProviderPool::default()
            },
        );
        state.templates.insert(pool_id.into());
    }

    pub(super) fn set_ready(&self, pool_id: &str, ready: u32) {
        self.state().pools.get_mut(pool_id).unwrap().ready = ready;
    }

    /// One provider reconcile, decided and applied without holding.
    fn apply(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError> {
        let mut state = self.state();
        state.reconciles += 1;
        if let Some(reason) = state.unavailable.clone() {
            return Err(PoolControlError::Unavailable(reason));
        }
        if let Some(observed_fence) = state
            .pools
            .get(&request.pool_id)
            .map(|pool| pool.op_fence)
            .filter(|fence| *fence > request.op_fence)
        {
            trace.pool = Some(PoolWriteDecision::RefusedStaleFence {
                pool_uid: None,
                held_fence: request.op_fence,
                observed_fence,
            });
            return Err(PoolControlError::Superseded);
        }
        if let Some(create) = state.unanswered {
            trace.writes_attempted.push(create);
            trace.creates_unanswered.push(create);
            return Err(PoolControlError::Unavailable("create unanswered".into()));
        }
        // An absent pool is created with its template; an existing one is patched.
        if state.pools.contains_key(&request.pool_id) {
            trace.writes_attempted.push(ProviderWrite::PoolPatch);
        } else {
            if !state.templates.contains(&request.pool_id) {
                trace.writes_attempted.push(ProviderWrite::TemplateCreate);
            }
            trace.writes_attempted.push(ProviderWrite::PoolCreate);
        }
        trace.pool = Some(PoolWriteDecision::Written { pool_uid: None });
        let pool = state.pools.entry(request.pool_id.clone()).or_default();
        pool.desired = request.target_replicas;
        pool.ready = pool.ready.min(request.target_replicas);
        pool.op_fence = request.op_fence;
        let applied = binding(&request.configuration);
        pool.binding = Some(applied.clone());
        state.templates.insert(request.pool_id.clone());
        Ok(applied)
    }
}

#[async_trait]
impl PoolControl for FakeControl {
    fn observe_with_binding(
        &self,
        pool_id: &str,
        binding: Option<&NativePoolBinding>,
    ) -> Option<PoolObservation> {
        self.state().pools.get(pool_id).map(|pool| PoolObservation {
            matches_binding: binding.is_some() && pool.binding.as_ref() == binding,
            desired_replicas: pool.desired,
            ready_replicas: pool.ready,
            observed: true,
            deleting: pool.deleting,
            op_fence: Some(pool.op_fence),
        })
    }

    fn changed(&self) -> Option<Arc<Notify>> {
        Some(self.changed.clone())
    }

    async fn wait_initial_sync(&self, budget: Duration) -> bool {
        let delay = self.state().sync_delay;
        match delay {
            Some(delay) => {
                tokio::time::sleep(delay.min(budget)).await;
                delay <= budget
            }
            None => true,
        }
    }

    async fn reconcile(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError> {
        let gate = self.state().gate.take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        self.apply(request, trace)
    }

    async fn retire(
        &self,
        pool_id: &str,
        _expected_pool_uid: Option<&str>,
        _expected_template_uid: Option<&str>,
    ) -> Result<PoolRemoval, PoolControlError> {
        let mut state = self.state();
        state.retires += 1;
        match state.pools.get(pool_id).map(|pool| pool.deleting) {
            Some(false) => {
                state.pools.get_mut(pool_id).unwrap().deleting = true;
                Ok(PoolRemoval::PendingPoolDeletion)
            }
            Some(true) => {
                state.pools.remove(pool_id);
                Ok(PoolRemoval::PendingTemplateDeletion)
            }
            None => {
                state.templates.remove(pool_id);
                Ok(PoolRemoval::Removed)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Wake {
    Pool(String),
    Lane(WarmPoolLane),
    Prepared(WarmPoolLane),
}

#[derive(Default)]
pub(super) struct FakeWake(Mutex<Vec<Wake>>);

impl FakeWake {
    pub(super) fn take(&self) -> Vec<Wake> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl PoolWake for FakeWake {
    fn pool_committed(&self, pool_id: &str) {
        self.0.lock().unwrap().push(Wake::Pool(pool_id.into()));
    }

    fn lane_committed(&self, lane: WarmPoolLane) {
        self.0.lock().unwrap().push(Wake::Lane(lane));
    }

    fn prepared_cutover(&self, lane: WarmPoolLane) {
        self.0.lock().unwrap().push(Wake::Prepared(lane));
    }
}

pub(super) struct StaticShards(Mutex<Option<OwnedShards>>);

impl StaticShards {
    pub(super) fn of(member: &str, mut buckets: Vec<u16>) -> Self {
        buckets.sort_unstable();
        Self(Mutex::new(Some(OwnedShards {
            member_id: member.into(),
            buckets,
        })))
    }

    pub(super) fn all(member: &str) -> Self {
        Self::of(
            member,
            (0..layer2_core::warm_pool::SHARD_BUCKET_COUNT).collect(),
        )
    }

    pub(super) fn set(&self, owned: Option<OwnedShards>) {
        *self.0.lock().unwrap() = owned;
    }
}

impl ShardOwnership for StaticShards {
    fn owned(&self) -> Option<OwnedShards> {
        self.0.lock().unwrap().clone()
    }
}

pub(super) struct FakePlanner;

impl PoolPlanner for FakePlanner {
    fn plan(&self, spec: &NativePoolSpec) -> Result<PlannedPool, WarmPoolV2Error> {
        Ok(PlannedPool {
            configuration: configuration(spec.clone()),
            isolation_profile_sha256: isolation(),
        })
    }
}

#[derive(Default)]
pub(super) struct FakeSource {
    desired: Mutex<HashMap<WarmPoolLane, DesiredLaneRelease>>,
    changed: Arc<Notify>,
}

impl FakeSource {
    /// Release `version` on `lane` with a fixed warm target of `replicas`.
    pub(super) fn release(
        &self,
        lane: WarmPoolLane,
        version: u32,
        replicas: u32,
    ) -> DesiredLaneRelease {
        let configuration = configuration(spec(&image(lane, version), 1000, 1024));
        let desired = DesiredLaneRelease {
            lane,
            image: configuration.spec.image.uri.clone(),
            target_replicas: replicas,
            pool_id: configuration.config_sha256.clone(),
            configuration,
            isolation_profile_sha256: isolation(),
        };
        self.desired.lock().unwrap().insert(lane, desired.clone());
        desired
    }
}

#[async_trait]
impl ReleaseDesiredSource for FakeSource {
    async fn desired_for_lane_generation(
        &self,
        lane: WarmPoolLane,
        generation: u64,
        capacity: ReleaseCapacity,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolV2Error> {
        let Some(base) = self.desired.lock().unwrap().get(&lane).cloned() else {
            return Ok(None);
        };
        let mut spec = base.configuration.spec.with_generation(generation);
        if let ReleaseCapacity::Inventory(Some(size)) = capacity {
            spec.cpu_millis = size.cpu_millis;
            spec.memory_mib = size.memory_mib;
        }
        let next_cfg = configuration(spec);
        Ok(Some(DesiredLaneRelease {
            lane: base.lane,
            image: base.image,
            target_replicas: base.target_replicas,
            pool_id: next_cfg.config_sha256.clone(),
            configuration: next_cfg,
            isolation_profile_sha256: base.isolation_profile_sha256,
        }))
    }

    fn changed(&self) -> Arc<Notify> {
        self.changed.clone()
    }
}

/// Every seam wired to its fake, owning all shards as `MEMBER`.
pub(super) struct Harness {
    pub(super) store: Arc<FakeStore>,
    pub(super) control: Arc<FakeControl>,
    pub(super) wake: Arc<FakeWake>,
    pub(super) source: Arc<FakeSource>,
    pub(super) shards: Arc<StaticShards>,
}

impl Harness {
    pub(super) fn new() -> Self {
        Self {
            store: Arc::new(FakeStore::default()),
            control: Arc::new(FakeControl::default()),
            wake: Arc::new(FakeWake::default()),
            source: Arc::new(FakeSource::default()),
            shards: Arc::new(StaticShards::all(MEMBER)),
        }
    }

    pub(super) fn lanes(&self) -> LaneReleaseController {
        LaneReleaseController::new(
            self.store.clone(),
            self.control.clone(),
            self.source.clone(),
            self.wake.clone(),
        )
    }

    pub(super) fn reconciler(&self) -> PoolTargetReconciler {
        PoolTargetReconciler::new(self.store.clone(), self.control.clone(), self.wake.clone())
    }

    pub(super) fn scheduler(&self, shards: Arc<StaticShards>) -> ReconcileScheduler {
        ReconcileScheduler::new(self.store.clone(), Arc::new(self.reconciler()), shards)
    }

    pub(super) fn admin(&self) -> WarmPoolV2Administration {
        WarmPoolV2Administration::new(
            self.store.clone(),
            self.control.clone(),
            self.source.clone(),
            Arc::new(FakePlanner),
            self.wake.clone(),
            MEMBER.into(),
        )
    }
}
