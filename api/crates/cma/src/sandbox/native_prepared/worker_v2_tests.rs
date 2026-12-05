//! Event-driven unit tests for `NativePreparedWorkerV2` (zero idle churn, consumption refill, cutover drain).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use futures_util::FutureExt as _;
use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    },
    sandbox::WarmSandboxState,
    warm_pool::{LaneRelease, PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus},
    OutboxStatus, SandboxId,
};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};
use metrics_exporter_prometheus::PrometheusBuilder;
use tokio::{
    sync::{watch, Notify},
    time::Instant,
};

use super::{
    NativePreparedWorkerV2, PreparedBufferPort, PreparedBufferTargets, PreparedSlotAdoption,
    PreparedSlotSummary,
};
use crate::{
    agent_manager::{
        relay::{WakeAfterCommit, WorkKind},
        shard_router::{DispatchRouting, ShardRouter},
    },
    sandbox::worker::fenced_timeout::OperationContext,
    store::{
        outbox_debts::GuardOutcome,
        warm_pools_v2::{
            adapter_contract::{
                AbortedClaimAbsence, CachedPoolView, DetachedHomeAuthority,
                NativePoolControlV2Port, V2ClaimRequest,
            },
            AdminAdmitOutcome, AdminPoolWriteRequest, ClaimGuardReceipt, EnsureColdTargetInput,
            LanePromotionOutcome, LaneReleaseDoc, LaneStageOutcome, Op1BClaimGuardInput,
            OpLeaseTakeoverOutcome, PoolStatusTransitionInput, PreparedRefillGuardInput,
            PromoteLaneCandidateInput, ReconcileObservation, StageLaneCandidateInput,
            WarmPoolTargetDoc, WarmPoolV2Store, WarmPoolV2StoreError,
        },
    },
    warm_pools_v2::metrics::PreparedPassCause,
};

struct MockStore {
    lanes: Mutex<Vec<LaneReleaseDoc>>,
    refill_calls: Mutex<usize>,
    adopt_calls: Mutex<usize>,
    abort_calls: Mutex<usize>,
    stale_adoption: bool,
    fail_cleanup_activation: bool,
}

impl MockStore {
    fn new(lanes: Vec<LaneReleaseDoc>) -> Self {
        Self {
            lanes: Mutex::new(lanes),
            refill_calls: Mutex::new(0),
            adopt_calls: Mutex::new(0),
            abort_calls: Mutex::new(0),
            stale_adoption: false,
            fail_cleanup_activation: false,
        }
    }
}

#[async_trait::async_trait]
impl WarmPoolV2Store for MockStore {
    async fn bootstrap_seed_lane_releases(
        &self,
        _: Option<&str>,
        _: Option<&str>,
        _: i64,
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_select_pool_and_guard_claim(
        &self,
        _: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_select_pool_for_prepared_refill(
        &self,
        input: &PreparedRefillGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        let mut count = self.refill_calls.lock().unwrap();
        *count += 1;
        Ok(ClaimGuardReceipt {
            claim_key: format!("{:064x}", *count),
            claim_name: format!("{:048x}", *count),
            pool_id: input.pool_id.clone(),
            debt_key: format!("debt-{}", *count),
            op_id: input.op_id.clone(),
            op_fence: input.op_fence,
            replayed: false,
            promoted_from_preparing: false,
        })
    }
    async fn tx_commit_adoption_and_detach(
        &self,
        _: &str,
        _: &str,
        _: &OperationContext,
        _: &DetachedHomeAuthority,
        _: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_commit_prepared_adoption(
        &self,
        _: &str,
        _: &str,
        _: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        *self.adopt_calls.lock().unwrap() += 1;
        if self.stale_adoption {
            return Err(WarmPoolV2StoreError::StaleFence);
        }
        Ok(Some("pool-agent-v1".into()))
    }
    async fn tx_activate_pool_claim_cleanup_on_abort(
        &self,
        _: &str,
        _: Option<&str>,
        _: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError> {
        *self.abort_calls.lock().unwrap() += 1;
        if self.fail_cleanup_activation {
            return Err(WarmPoolV2StoreError::Conflict("fixture_activate_cleanup"));
        }
        Ok(GuardOutcome::Applied(OutboxStatus::Pending))
    }
    async fn tx_stage_lane_candidate(
        &self,
        _: &StageLaneCandidateInput,
    ) -> Result<LaneStageOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_promote_lane_candidate(
        &self,
        _: &PromoteLaneCandidateInput,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_abort_expired_candidate(
        &self,
        _: WarmPoolLane,
        _: u64,
        _: &str,
        _: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_abort_lane_candidate(
        &self,
        _: WarmPoolLane,
        _: u64,
        _: &str,
        _: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_retarget_lane_default(
        &self,
        _: WarmPoolLane,
        _: &str,
        _: u32,
        _: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_ensure_on_demand_cold_target(
        &self,
        _: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_transition_pool_status(
        &self,
        _: &PoolStatusTransitionInput,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_record_reconcile_observation(
        &self,
        _: &str,
        _: u64,
        _: WarmPoolStatus,
        _: &ReconcileObservation,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_reacquire_or_takeover_pool_op(
        &self,
        _: &str,
        _: &str,
        _: PoolOpKind,
        _: &str,
        _: i64,
    ) -> Result<OpLeaseTakeoverOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_admin_admit_pool_op(
        &self,
        _: &AdminPoolWriteRequest,
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn list_owned_non_retired_targets(
        &self,
        _: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn list_owned_lane_releases(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        Ok(self
            .lanes
            .lock()
            .unwrap()
            .iter()
            .filter(|doc| shards.contains(&doc.release.shard_id))
            .cloned()
            .collect())
    }
    async fn get_lane_release(
        &self,
        _: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn get_target(&self, _: &str) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn list_targets_for_admin(
        &self,
        _: Option<WarmPoolLane>,
        _: bool,
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        unreachable!()
    }
}

struct MockAdapter {
    pool: Mutex<Option<CachedPoolView>>,
    fail_claim: Mutex<bool>,
    claim_calls: Mutex<usize>,
    watch_tx: watch::Sender<u64>,
}

impl MockAdapter {
    fn new(pool: Option<CachedPoolView>) -> Self {
        let (watch_tx, _) = watch::channel(0);
        Self {
            pool: Mutex::new(pool),
            fail_claim: Mutex::new(false),
            claim_calls: Mutex::new(0),
            watch_tx,
        }
    }
}

#[async_trait::async_trait]
impl NativePoolControlV2Port for MockAdapter {
    fn select_cached(&self, image: &str, lane: Option<WarmPoolLane>) -> Option<CachedPoolView> {
        self.pool
            .lock()
            .unwrap()
            .clone()
            .filter(|v| v.image == image && v.lane == lane)
    }
    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView> {
        self.pool
            .lock()
            .unwrap()
            .clone()
            .filter(|v| v.pool_id == pool_id)
    }
    fn watch_changed(&self) -> watch::Receiver<u64> {
        self.watch_tx.subscribe()
    }
    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority> {
        *self.claim_calls.lock().unwrap() += 1;
        if *self.fail_claim.lock().unwrap() {
            return Err(AdapterError::Unavailable("simulated claim failure".into()));
        }
        let receipt = HomeVolumeReceipt {
            native_authority: None,
            volume_id: req.home_volume_request.volume_id.clone(),
            request_sha256: req.home_volume_request.computed_sha256(),
            storage_reference: format!("pvc-{}", req.sandbox_id),
            storage_generation: "uid-pvc".into(),
        };
        Ok(DetachedHomeAuthority {
            claim_name: req.authority.fence.claim_name.clone(),
            claim_uid: "uid-claim".into(),
            sandbox_name: format!("asbx-{}", req.sandbox_id),
            sandbox_uid: "uid-asbx".into(),
            pvc_name: receipt.storage_reference.clone(),
            pvc_uid: receipt.storage_generation.clone(),
            pool_id: req.pool_id.clone(),
            image: self
                .pool
                .lock()
                .unwrap()
                .as_ref()
                .map(|p| p.image.clone())
                .unwrap_or_default(),
            home_attachment: HomeVolumeAttachment {
                request: req.home_volume_request.clone(),
                receipt: receipt.clone(),
            },
            home_receipt: receipt,
        })
    }
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        _: &str,
        _: &str,
        _: &layer3_adapter::agent_sandbox::AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        unreachable!()
    }
}

struct MockBuffer {
    slots: Mutex<Vec<PreparedSlotSummary>>,
    retired: Mutex<Vec<(SandboxId, String)>>,
    reservation_queries: Mutex<usize>,
}

impl MockBuffer {
    fn new(slots: Vec<PreparedSlotSummary>) -> Self {
        Self {
            slots: Mutex::new(slots),
            retired: Mutex::new(Vec::new()),
            reservation_queries: Mutex::new(0),
        }
    }
}

#[async_trait::async_trait]
impl PreparedBufferPort for MockBuffer {
    async fn list_lane_slots(&self, _: WarmPoolLane) -> Result<Vec<PreparedSlotSummary>, String> {
        *self.reservation_queries.lock().unwrap() += 1;
        Ok(self.slots.lock().unwrap().clone())
    }
    async fn mark_slot_retiring(
        &self,
        _: WarmPoolLane,
        _: &str,
        sandbox_id: &SandboxId,
    ) -> Result<(), String> {
        self.retired
            .lock()
            .unwrap()
            .push((sandbox_id.clone(), "lane_release_cutover".into()));
        for slot in self.slots.lock().unwrap().iter_mut() {
            if &slot.sandbox_id == sandbox_id {
                slot.state = WarmSandboxState::Retiring;
            }
        }
        Ok(())
    }
    async fn reserve_home_request(
        &self,
        _: WarmPoolLane,
        _: &str,
        sandbox: &SandboxId,
    ) -> Result<HomeVolumeRequest, String> {
        Ok(HomeVolumeRequest {
            volume_id: format!("home-{sandbox}"),
            sandbox_id: sandbox.to_string(),
            policy: test_policy(),
            scope: None,
        })
    }

    async fn commit_claimed_slot(
        &self,
        store: &dyn WarmPoolV2Store,
        slot: PreparedSlotAdoption<'_>,
    ) -> Result<Option<String>, String> {
        let settled = store
            .tx_commit_prepared_adoption(&slot.claim.claim_key, &slot.claim.debt_key, slot.now_ms)
            .await
            .map_err(|error| error.to_string())?;
        self.slots.lock().unwrap().push(PreparedSlotSummary {
            sandbox_id: slot.sandbox_id.clone(),
            state: WarmSandboxState::Preparing,
            image: slot.image.to_owned(),
        });
        Ok(settled)
    }

    async fn advance_lane(&self, _: WarmPoolLane, _: &str, _: usize) -> Result<(), String> {
        Ok(())
    }
}

fn test_policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: HomeVolumeMode::LegacySnapshot,
        storage_class: "standard-rwo".into(),
        capacity_gib: 10,
        template_name: "tpl-default".into(),
        template_generation: "gen-1".into(),
    }
}

pub(crate) fn test_routing(member: &str) -> (Arc<ShardRouter>, DispatchRouting, WakeAfterCommit) {
    let (router, routing) = DispatchRouting::standalone(member.into());
    let started = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://fixture.invalid".into(),
                        expires_at_ms: 60_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: started,
                valid_until: started + Duration::from_secs(60),
            }),
            started,
        )
        .unwrap();
    let wake = WakeAfterCommit::with_lanes(
        routing.clone(),
        member.into(),
        std::array::from_fn(|_| Arc::new(Notify::new())),
    );
    (router, routing, wake)
}

fn lane_doc(image: &str, pool_id: &str) -> LaneReleaseDoc {
    let mut release = LaneRelease::bootstrap(WarmPoolLane::Agent);
    release.release_seq = 1;
    release.active_image = Some(image.to_owned());
    release.active_default_pool_id = Some(pool_id.to_owned());
    LaneReleaseDoc {
        release,
        candidate_target_replicas: None,
        updated_at_ms: 1_000,
    }
}

fn cached_pool(pool_id: &str, image: &str) -> CachedPoolView {
    CachedPoolView {
        pool_id: pool_id.to_owned(),
        template_name: "tpl-agent".into(),
        image: image.to_owned(),
        lane: Some(WarmPoolLane::Agent),
        mode: WarmPoolMode::LaneDefault,
        spec_replicas: 2,
        ready_replicas: 2,
        op_fence: 1,
        observed_at_ms: 1_000,
    }
}

#[tokio::test]
async fn idle_steady_state_produces_zero_churn_and_never_self_destructs_by_age() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(vec![
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-ready-1".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-ready-2".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
        },
    ]));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        adapter.clone(),
        buffer.clone(),
        routing,
        wake,
        PreparedBufferTargets {
            agent: 2,
            machine: 0,
        },
    );

    let shard = WarmPoolLane::Agent.shard_id();
    // Even hours later, zero retirements and zero claim calls happen when image matches.
    let summary = worker
        .reconcile_once(PreparedPassCause::SafetyTick, &[shard], 10_000_000)
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 0);
    assert_eq!(summary.refilled, 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert!(buffer.retired.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cutover_drains_old_image_immediately_and_refills_deficit_on_new_image() {
    let (_router, routing, wake) = test_routing("member-a");
    let warm_pool_notify = wake.lane_notify(WorkKind::WarmPool);
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v2",
        "pool-agent-v2",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v2",
        "example.invalid/agent:v2",
    ))));
    let buffer = Arc::new(MockBuffer::new(vec![PreparedSlotSummary {
        sandbox_id: SandboxId("prep-old-v1".into()),
        state: WarmSandboxState::Ready,
        image: "example.invalid/agent:v1".into(),
    }]));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        adapter.clone(),
        buffer.clone(),
        routing,
        wake,
        PreparedBufferTargets {
            agent: 1,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Cutover,
            &[WarmPoolLane::Agent.shard_id()],
            2_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 1);
    assert_eq!(summary.refilled, 1);
    assert_eq!(buffer.retired.lock().unwrap().len(), 1);
    assert_eq!(buffer.retired.lock().unwrap()[0].1, "lane_release_cutover");
    assert_eq!(*store.refill_calls.lock().unwrap(), 1);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 1);
    assert!(warm_pool_notify.notified().now_or_never().is_some());
}

#[tokio::test]
async fn aborted_refill_activates_cleanup_and_pokes_outbox_without_adopting() {
    let (_router, routing, wake) = test_routing("member-a");
    let outbox_notify = wake.lane_notify(WorkKind::Outbox);
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    *adapter.fail_claim.lock().unwrap() = true;
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        adapter,
        buffer,
        routing,
        wake,
        PreparedBufferTargets {
            agent: 1,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Consumption,
            &[WarmPoolLane::Agent.shard_id()],
            3_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 1);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 1);
    assert!(outbox_notify.notified().now_or_never().is_some());
}

#[tokio::test]
async fn stale_prepared_adoption_requests_cleanup_without_counting_a_slot() {
    let image = "example.invalid/agent:v1";
    let pool = "pool-agent-v1";
    let (_router, routing, wake) = test_routing("member-a");
    let outbox = wake.lane_notify(WorkKind::Outbox);
    let mut guarded = MockStore::new(vec![lane_doc(image, pool)]);
    guarded.stale_adoption = true;
    let store = Arc::new(guarded);
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        Arc::new(MockAdapter::new(Some(cached_pool(pool, image)))),
        buffer.clone(),
        routing,
        wake,
        PreparedBufferTargets {
            agent: 1,
            machine: 0,
        },
    );
    let summary = worker
        .reconcile_once(
            PreparedPassCause::Consumption,
            &[WarmPoolLane::Agent.shard_id()],
            3_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 1);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 1);
    assert_eq!(*store.abort_calls.lock().unwrap(), 1);
    assert!(buffer.slots.lock().unwrap().is_empty());
    assert!(outbox.notified().now_or_never().is_some());
}

#[tokio::test]
async fn refill_aborts_propagate_activation_failure_without_an_outbox_wake() {
    for fail_claim in [true, false] {
        let image = "example.invalid/agent:v1";
        let pool = "pool-agent-v1";
        let (_router, routing, wake) = test_routing("member-a");
        let outbox = wake.lane_notify(WorkKind::Outbox);
        let mut guarded = MockStore::new(vec![lane_doc(image, pool)]);
        guarded.stale_adoption = true;
        guarded.fail_cleanup_activation = true;
        let store = Arc::new(guarded);
        let adapter = Arc::new(MockAdapter::new(Some(cached_pool(pool, image))));
        *adapter.fail_claim.lock().unwrap() = fail_claim;
        let buffer = Arc::new(MockBuffer::new(Vec::new()));
        let worker = NativePreparedWorkerV2::new(
            store.clone(),
            adapter,
            buffer.clone(),
            routing,
            wake,
            PreparedBufferTargets {
                agent: 1,
                machine: 0,
            },
        );
        let error = worker
            .refill_one_slot(WarmPoolLane::Agent, image, pool, "template", 3_000)
            .await
            .unwrap_err();
        assert!(error.contains("fixture_activate_cleanup"), "{error}");
        assert_eq!(*store.abort_calls.lock().unwrap(), 1);
        assert_eq!(*store.adopt_calls.lock().unwrap(), usize::from(!fail_claim));
        assert!(buffer.slots.lock().unwrap().is_empty());
        assert!(outbox.notified().now_or_never().is_none());
    }
}

#[tokio::test]
async fn reservation_reads_count_only_the_reservation_queries_a_pass_issues() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _local = ::metrics::set_default_local_recorder(&recorder);
    crate::warm_pools_v2::metrics::initialize();
    let shard = WarmPoolLane::Agent.shard_id();
    let targets = PreparedBufferTargets {
        agent: 1,
        machine: 0,
    };

    // A lane with no active image is read, but its reservations are not.
    let mut lane_only = lane_doc("example.invalid/agent:v1", "pool-agent-v1");
    lane_only.release.active_image = None;
    let (_router, routing, wake) = test_routing("member-a");
    let idle = Arc::new(MockBuffer::new(Vec::new()));
    NativePreparedWorkerV2::new(
        Arc::new(MockStore::new(vec![lane_only])),
        Arc::new(MockAdapter::new(None)),
        idle.clone(),
        routing,
        wake,
        targets,
    )
    .reconcile_once(PreparedPassCause::SafetyTick, &[shard], 1_000)
    .await
    .unwrap();
    assert_eq!(*idle.reservation_queries.lock().unwrap(), 0);

    // A satisfied lane issues exactly one reservation query.
    let (_router, routing, wake) = test_routing("member-a");
    let satisfied = Arc::new(MockBuffer::new(vec![PreparedSlotSummary {
        sandbox_id: SandboxId("prep-ready-1".into()),
        state: WarmSandboxState::Ready,
        image: "example.invalid/agent:v1".into(),
    }]));
    NativePreparedWorkerV2::new(
        Arc::new(MockStore::new(vec![lane_doc(
            "example.invalid/agent:v1",
            "pool-agent-v1",
        )])),
        Arc::new(MockAdapter::new(None)),
        satisfied.clone(),
        routing,
        wake,
        targets,
    )
    .reconcile_once(PreparedPassCause::Consumption, &[shard], 2_000)
    .await
    .unwrap();
    assert_eq!(*satisfied.reservation_queries.lock().unwrap(), 1);

    let scrape = handle.render();
    for row in [
        "cma_warm_pool_controller_steps_total{controller=\"prepared_buffer\",step=\"safety_tick\"} 1",
        "cma_warm_pool_prepared_buffer_reads_total{cause=\"safety_tick\"} 0",
        "cma_warm_pool_controller_steps_total{controller=\"prepared_buffer\",step=\"consumption\"} 1",
        "cma_warm_pool_prepared_buffer_reads_total{cause=\"consumption\"} 1",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
}
