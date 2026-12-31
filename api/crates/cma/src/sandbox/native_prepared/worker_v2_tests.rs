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
    NativePreparedWorkerV2, PreparedBufferPort, PreparedBufferTargets, PreparedPoolIdentity,
    PreparedSlotAdoption, PreparedSlotSummary,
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

type Hook = Mutex<Option<Box<dyn FnMut() + Send>>>;

struct MockStore {
    lanes: Mutex<Vec<LaneReleaseDoc>>,
    refill_calls: Mutex<usize>,
    adopt_calls: Mutex<usize>,
    abort_calls: Mutex<usize>,
    stale_adoption: bool,
    fail_cleanup_activation: bool,
    on_refill_guard: Hook,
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
            on_refill_guard: Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl WarmPoolV2Store for MockStore {
    async fn pending_claim_diagnostics(
        &self,
        _: &str,
    ) -> Result<Vec<crate::store::outbox_debts::PoolClaimDiagnostic>, WarmPoolV2StoreError> {
        Ok(Vec::new())
    }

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
        let count = {
            let mut count = self.refill_calls.lock().unwrap();
            *count += 1;
            *count
        };
        if let Some(hook) = self.on_refill_guard.lock().unwrap().as_mut() {
            hook();
        }
        Ok(ClaimGuardReceipt {
            claim_key: format!("{count:064x}"),
            claim_name: format!("{count:048x}"),
            pool_id: input.pool_id.clone(),
            debt_key: format!("debt-{count}"),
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
        _ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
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
    async fn get_target(
        &self,
        id: &str,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let lanes = self.lanes.lock().unwrap();
        Ok(lanes.iter().find_map(|row| {
            let release = &row.release;
            if release.active_default_pool_id.as_deref() != Some(id) {
                return None;
            }
            Some(crate::store::warm_pools_v2::synthetic_pool_target(
                release.lane,
                id,
                release.active_image.as_deref()?,
                WarmPoolMode::LaneDefault,
                WarmPoolStatus::Active,
                row.updated_at_ms,
            ))
        }))
    }
    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<LaneReleaseDoc>), WarmPoolV2StoreError> {
        unreachable!()
    }
}

struct MockAdapter {
    pool: Mutex<Option<CachedPoolView>>,
    fail_claim: Mutex<bool>,
    claim_calls: Mutex<usize>,
    watch_tx: Mutex<Option<watch::Sender<u64>>>,
}

impl MockAdapter {
    fn new(pool: Option<CachedPoolView>) -> Self {
        let (watch_tx, _) = watch::channel(0);
        Self {
            pool: Mutex::new(pool),
            fail_claim: Mutex::new(false),
            claim_calls: Mutex::new(0),
            watch_tx: Mutex::new(Some(watch_tx)),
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
        self.watch_tx
            .lock()
            .unwrap()
            .as_ref()
            .map_or_else(|| watch::channel(0).1, watch::Sender::subscribe)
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
    accepts_release: Mutex<bool>,
    reservation_queries: Mutex<usize>,
    synced_targets: Mutex<Vec<usize>>,
    advance_calls: Mutex<usize>,
    advance_progress: Mutex<bool>,
    on_list_slots: Hook,
    on_advance: Hook,
    on_reserve: Hook,
}

impl MockBuffer {
    fn new(slots: Vec<PreparedSlotSummary>) -> Self {
        Self {
            slots: Mutex::new(slots),
            retired: Mutex::new(Vec::new()),
            accepts_release: Mutex::new(true),
            reservation_queries: Mutex::new(0),
            synced_targets: Mutex::new(Vec::new()),
            advance_calls: Mutex::new(0),
            advance_progress: Mutex::new(false),
            on_list_slots: Mutex::new(None),
            on_advance: Mutex::new(None),
            on_reserve: Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl PreparedBufferPort for MockBuffer {
    fn accepts_release(&self, _: WarmPoolLane, _: &str) -> bool {
        *self.accepts_release.lock().unwrap()
    }
    async fn list_lane_slots(&self, _: WarmPoolLane) -> Result<Vec<PreparedSlotSummary>, String> {
        *self.reservation_queries.lock().unwrap() += 1;
        if let Some(hook) = self.on_list_slots.lock().unwrap().as_mut() {
            hook();
        }
        Ok(self.slots.lock().unwrap().clone())
    }
    async fn resolve_pool_identity(
        &self,
        _: WarmPoolLane,
        _: &str,
        release_seq: u64,
        active_pool_id: &str,
    ) -> Result<Option<PreparedPoolIdentity>, String> {
        Ok(Some(PreparedPoolIdentity {
            release_seq,
            pool_id: Some(active_pool_id.to_owned()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        }))
    }
    async fn sync_target(&self, _: WarmPoolLane, _: &str, target: usize) -> Result<(), String> {
        self.synced_targets.lock().unwrap().push(target);
        Ok(())
    }
    async fn mark_old_image_slot_retiring(
        &self,
        _: WarmPoolLane,
        active_image: &str,
        _: &PreparedPoolIdentity,
        sandbox_id: &SandboxId,
    ) -> Result<bool, String> {
        assert!(
            !self.synced_targets.lock().unwrap().is_empty(),
            "target must sync before retirement"
        );
        let mut matched = false;
        for slot in self.slots.lock().unwrap().iter_mut() {
            if &slot.sandbox_id == sandbox_id
                && slot.image != active_image
                && matches!(
                    slot.state,
                    WarmSandboxState::Preparing
                        | WarmSandboxState::Bootstrapping
                        | WarmSandboxState::Ready
                )
            {
                slot.state = WarmSandboxState::Retiring;
                matched = true;
            }
        }
        if matched {
            self.retired
                .lock()
                .unwrap()
                .push((sandbox_id.clone(), "lane_release_cutover".into()));
        }
        Ok(matched)
    }
    async fn mark_generation_mismatched_slots_retiring(
        &self,
        _: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        _: usize,
    ) -> Result<usize, String> {
        assert!(
            !self.synced_targets.lock().unwrap().is_empty(),
            "target must sync before generation-mismatch retirement"
        );
        let mut slots = self.slots.lock().unwrap();
        let mut retired = 0_usize;
        for slot in slots.iter_mut() {
            if slot.state != WarmSandboxState::Ready || slot.image != active_image {
                continue;
            }
            let mismatch = identity
                .pool_id
                .as_deref()
                .is_some_and(|pid| slot.pool_id.as_deref() != Some(pid))
                || identity
                    .template_name
                    .as_deref()
                    .is_some_and(|tn| slot.template_name.as_deref() != Some(tn))
                || identity
                    .pool_uid
                    .as_deref()
                    .is_some_and(|puid| slot.pool_uid.as_deref() != Some(puid))
                || identity
                    .template_uid
                    .as_deref()
                    .is_some_and(|tuid| slot.template_uid.as_deref() != Some(tuid));
            if mismatch {
                slot.state = WarmSandboxState::Retiring;
                self.retired
                    .lock()
                    .unwrap()
                    .push((slot.sandbox_id.clone(), "lane_generation_changed".into()));
                retired += 1;
            }
        }
        Ok(retired)
    }
    async fn mark_excess_slots_retiring(
        &self,
        _: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        desired: usize,
    ) -> Result<usize, String> {
        assert!(
            !self.synced_targets.lock().unwrap().is_empty(),
            "target must sync before surplus retirement"
        );
        let mut slots = self.slots.lock().unwrap();
        let mut matching: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                matches!(
                    s.state,
                    WarmSandboxState::Preparing
                        | WarmSandboxState::Bootstrapping
                        | WarmSandboxState::Ready
                ) && s.image == active_image
                    && identity
                        .pool_id
                        .as_deref()
                        .is_none_or(|pid| s.pool_id.as_deref() == Some(pid))
                    && identity
                        .template_name
                        .as_deref()
                        .is_none_or(|tn| s.template_name.as_deref() == Some(tn))
                    && identity
                        .pool_uid
                        .as_deref()
                        .is_none_or(|puid| s.pool_uid.as_deref() == Some(puid))
                    && identity
                        .template_uid
                        .as_deref()
                        .is_none_or(|tuid| s.template_uid.as_deref() == Some(tuid))
            })
            .map(|(i, _)| i)
            .collect();
        matching.sort_by(|a, b| slots[*a].sandbox_id.0.cmp(&slots[*b].sandbox_id.0));
        if matching.len() <= desired {
            return Ok(0);
        }
        let mut retired = 0_usize;
        for &idx in matching[desired..].iter().rev() {
            if slots[idx].state != WarmSandboxState::Ready {
                continue;
            }
            slots[idx].state = WarmSandboxState::Retiring;
            self.retired.lock().unwrap().push((
                slots[idx].sandbox_id.clone(),
                "prepared_target_surplus".into(),
            ));
            retired += 1;
        }
        Ok(retired)
    }
    async fn reserve_home_request(
        &self,
        _: WarmPoolLane,
        _: &str,
        sandbox: &SandboxId,
    ) -> Result<HomeVolumeRequest, String> {
        if let Some(hook) = self.on_reserve.lock().unwrap().as_mut() {
            hook();
        }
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
            pool_id: Some(slot.authority.pool_id.clone()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        });
        Ok(settled)
    }

    async fn advance_lane(&self, _: WarmPoolLane, _: &str, _: usize) -> Result<bool, String> {
        *self.advance_calls.lock().unwrap() += 1;
        if let Some(hook) = self.on_advance.lock().unwrap().as_mut() {
            hook();
        }
        Ok(*self.advance_progress.lock().unwrap())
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
        pool_uid: Some("uid-agent".into()),
        template_uid: Some("tuid-agent".into()),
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
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-ready-2".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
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
        pool_id: Some("pool-agent-v1".into()),
        template_name: Some("tpl-agent".into()),
        pool_uid: Some("uid-agent".into()),
        template_uid: Some("tuid-agent".into()),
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
        pool_id: Some("pool-agent-v1".into()),
        template_name: Some("tpl-agent".into()),
        pool_uid: Some("uid-agent".into()),
        template_uid: Some("tuid-agent".into()),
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

#[tokio::test]
async fn scale_down_to_zero_syncs_target_retires_surplus_and_advances_work() {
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
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-ready-2".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
    ]));
    let worker = NativePreparedWorkerV2::new(
        store,
        adapter,
        buffer.clone(),
        routing,
        wake,
        PreparedBufferTargets {
            agent: 0,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::SafetyTick,
            &[WarmPoolLane::Agent.shard_id()],
            5_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 0);
    assert_eq!(summary.drained_for_surplus, 2);
    assert_eq!(summary.refilled, 0);
    assert_eq!(*buffer.synced_targets.lock().unwrap(), vec![0]);
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 1);
    let retired = buffer.retired.lock().unwrap();
    assert_eq!(
        *retired,
        vec![
            (
                SandboxId("prep-ready-2".into()),
                "prepared_target_surplus".into()
            ),
            (
                SandboxId("prep-ready-1".into()),
                "prepared_target_surplus".into()
            ),
        ]
    );
}

#[tokio::test]
async fn partial_scale_down_retains_lowest_id_and_excludes_inflight_preparing() {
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
            sandbox_id: SandboxId("prep-a".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-b".into()),
            state: WarmSandboxState::Preparing,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-c".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
    ]));
    let worker = NativePreparedWorkerV2::new(
        store,
        adapter,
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
            PreparedPassCause::SafetyTick,
            &[WarmPoolLane::Agent.shard_id()],
            6_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_surplus, 1);
    assert_eq!(summary.drained_for_cutover, 0);
    // Lowest ID `prep-a` retained, in-flight `prep-b` untouched, highest Ready `prep-c` retired.
    assert_eq!(
        *buffer.retired.lock().unwrap(),
        vec![(SandboxId("prep-c".into()), "prepared_target_surplus".into())]
    );
}

#[tokio::test]
async fn same_digest_generation_change_retires_old_pool_slot_and_refills_new_pool() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-gen1",
    )]));
    let mut new_pool = cached_pool("pool-agent-gen1", "example.invalid/agent:v1");
    new_pool.template_name = "tpl-agent-gen1".into();
    new_pool.pool_uid = Some("uid-gen1".into());
    new_pool.template_uid = Some("tuid-gen1".into());
    let adapter = Arc::new(MockAdapter::new(Some(new_pool)));
    let buffer = Arc::new(MockBuffer::new(vec![PreparedSlotSummary {
        sandbox_id: SandboxId("prep-gen0".into()),
        state: WarmSandboxState::Ready,
        image: "example.invalid/agent:v1".into(),
        pool_id: Some("pool-agent-gen0".into()),
        template_name: Some("tpl-agent-gen0".into()),
        pool_uid: Some("uid-gen0".into()),
        template_uid: Some("tuid-gen0".into()),
    }]));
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

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Cutover,
            &[WarmPoolLane::Agent.shard_id()],
            7_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 1);
    assert_eq!(summary.drained_for_surplus, 0);
    assert_eq!(summary.refilled, 1);
    assert_eq!(
        *buffer.retired.lock().unwrap(),
        vec![(
            SandboxId("prep-gen0".into()),
            "lane_generation_changed".into()
        )]
    );
    assert_eq!(*store.refill_calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn uid_only_replacement_at_target_zero_retires_stale_slot_after_target_sync() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let mut replaced = cached_pool("pool-agent-v1", "example.invalid/agent:v1");
    replaced.pool_uid = Some("uid-new".into());
    replaced.template_uid = Some("tuid-new".into());
    let adapter = Arc::new(MockAdapter::new(Some(replaced)));
    let buffer = Arc::new(MockBuffer::new(vec![PreparedSlotSummary {
        sandbox_id: SandboxId("prep-stale-uid".into()),
        state: WarmSandboxState::Ready,
        image: "example.invalid/agent:v1".into(),
        pool_id: Some("pool-agent-v1".into()),
        template_name: Some("tpl-agent".into()),
        pool_uid: Some("uid-old".into()),
        template_uid: Some("tuid-old".into()),
    }]));
    let worker = NativePreparedWorkerV2::new(
        store,
        adapter,
        buffer.clone(),
        routing,
        wake,
        PreparedBufferTargets {
            agent: 0,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::SafetyTick,
            &[WarmPoolLane::Agent.shard_id()],
            8_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 1);
    assert_eq!(summary.drained_for_surplus, 0);
    assert_eq!(*buffer.synced_targets.lock().unwrap(), vec![0]);
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 1);
    assert_eq!(
        *buffer.retired.lock().unwrap(),
        vec![(
            SandboxId("prep-stale-uid".into()),
            "lane_generation_changed".into()
        )]
    );
}

#[tokio::test]
async fn selected_pool_cache_miss_defers_refill_without_picking_other_same_image_pool() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-selected-missing",
    )]));
    // Cache holds a different same-image pool; get_cached("pool-selected-missing") returns None.
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-other-same-image",
        "example.invalid/agent:v1",
    ))));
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
            9_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.skipped_no_pool, 1);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn drain_during_list_slots_skips_target_sync_retirement_and_refill() {
    let (router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    *buffer.on_list_slots.lock().unwrap() = Some(Box::new(move || router.drain()));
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

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Reflector,
            &[WarmPoolLane::Agent.shard_id()],
            10_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 0);
    assert!(buffer.synced_targets.lock().unwrap().is_empty());
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 0);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn drain_during_advance_lane_stops_before_starting_prepared_refill() {
    let (router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    *buffer.on_advance.lock().unwrap() = Some(Box::new(move || router.drain()));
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

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Reflector,
            &[WarmPoolLane::Agent.shard_id()],
            11_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 0);
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 1);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn drain_during_reserve_home_stops_before_incrementing_active_claims() {
    let (router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    *buffer.on_reserve.lock().unwrap() = Some(Box::new(move || router.drain()));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        adapter.clone(),
        buffer,
        routing,
        wake,
        PreparedBufferTargets {
            agent: 2,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Consumption,
            &[WarmPoolLane::Agent.shard_id()],
            12_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 0);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn drain_after_refill_guard_skips_k8s_claim_activates_cleanup_and_breaks_loop() {
    let (router, routing, wake) = test_routing("member-a");
    let outbox = wake.lane_notify(WorkKind::Outbox);
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    *store.on_refill_guard.lock().unwrap() = Some(Box::new(move || router.drain()));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    let worker = NativePreparedWorkerV2::new(
        store.clone(),
        adapter.clone(),
        buffer,
        routing,
        wake,
        PreparedBufferTargets {
            agent: 2,
            machine: 0,
        },
    );

    let summary = worker
        .reconcile_once(
            PreparedPassCause::Consumption,
            &[WarmPoolLane::Agent.shard_id()],
            13_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 1);
    assert_eq!(*store.refill_calls.lock().unwrap(), 1);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 1);
    // The guard is pending for its shard owner. This draining member has no work scope.
    assert!(outbox.notified().now_or_never().is_none());
}

#[tokio::test]
async fn shutdown_stops_reconcile_once_and_spawn_exits_promptly_after_watch_close() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    let (stop_tx, stop_rx) = watch::channel(true);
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
    )
    .with_shutdown(stop_rx);
    let summary = worker
        .reconcile_once(
            PreparedPassCause::Startup,
            &[WarmPoolLane::Agent.shard_id()],
            14_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(*buffer.reservation_queries.lock().unwrap(), 0);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    drop(stop_tx);

    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(Vec::new()));
    let adapter = Arc::new(MockAdapter::new(None));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = NativePreparedWorkerV2::new(
        store,
        adapter.clone(),
        buffer,
        routing,
        wake,
        PreparedBufferTargets {
            agent: 0,
            machine: 0,
        },
    )
    .spawn(stop_rx);
    tokio::task::yield_now().await;
    // Closing the reflector watch channel must not block shutdown on the 30s safety tick.
    adapter.watch_tx.lock().unwrap().take();
    tokio::task::yield_now().await;
    stop_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("worker must exit promptly on shutdown after reflector watch closes")
        .unwrap();
}

#[tokio::test]
async fn retiring_slots_self_notify_prepared_buffer_and_cutover_wakes_outbox_while_idle_stays_silent(
) {
    // 1. Cutover marks old-image slot Retiring -> wakes Outbox and self-notifies PreparedBuffer.
    let (_router, routing, wake) = test_routing("member-a");
    let prepared_notify = wake.lane_notify(WorkKind::PreparedBuffer);
    let outbox_notify = wake.lane_notify(WorkKind::Outbox);
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v2",
        "pool-agent-v2",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v2",
        "example.invalid/agent:v2",
    ))));
    let buffer = Arc::new(MockBuffer::new(vec![
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-old-v1".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v1".into(),
            pool_id: Some("pool-agent-v1".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
        PreparedSlotSummary {
            sandbox_id: SandboxId("prep-new-v2".into()),
            state: WarmSandboxState::Ready,
            image: "example.invalid/agent:v2".into(),
            pool_id: Some("pool-agent-v2".into()),
            template_name: Some("tpl-agent".into()),
            pool_uid: Some("uid-agent".into()),
            template_uid: Some("tuid-agent".into()),
        },
    ]));
    *buffer.advance_progress.lock().unwrap() = true;
    let worker = NativePreparedWorkerV2::new(
        store,
        adapter,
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
            15_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 1);
    assert!(
        outbox_notify.notified().now_or_never().is_some(),
        "cutover retirement must wake Outbox immediately for home_storage_release debt"
    );
    assert!(
        prepared_notify.notified().now_or_never().is_some(),
        "retiring slot advancement must self-notify PreparedBuffer without waiting 30s"
    );

    // 2. Subsequent pass with the slot already Retiring and no live surplus still self-notifies
    //    when advance_lane makes progress so multi-step retirement finishes without safety-tick stalls.
    let summary = worker
        .reconcile_once(
            PreparedPassCause::Consumption,
            &[WarmPoolLane::Agent.shard_id()],
            16_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 0);
    assert!(
        prepared_notify.notified().now_or_never().is_some(),
        "already-Retiring slot advancing a cleanup step must self-notify PreparedBuffer"
    );

    // 3. Steady state with 0 retiring slots and target satisfied must NEVER self-notify.
    buffer
        .slots
        .lock()
        .unwrap()
        .retain(|s| s.state != WarmSandboxState::Retiring);
    let summary = worker
        .reconcile_once(
            PreparedPassCause::SafetyTick,
            &[WarmPoolLane::Agent.shard_id()],
            17_000,
        )
        .await
        .unwrap();
    assert_eq!(summary.drained_for_cutover, 0);
    assert!(
        prepared_notify.notified().now_or_never().is_none(),
        "idle steady state with 0 retiring slots must not self-notify PreparedBuffer"
    );
}

#[tokio::test]
async fn unaccepted_lane_release_skips_refills_claims_and_aborts_while_advancing_retiring_work() {
    let (_router, routing, wake) = test_routing("member-a");
    let store = Arc::new(MockStore::new(vec![lane_doc(
        "example.invalid/agent:v1",
        "pool-agent-v1",
    )]));
    let adapter = Arc::new(MockAdapter::new(Some(cached_pool(
        "pool-agent-v1",
        "example.invalid/agent:v1",
    ))));
    let buffer = Arc::new(MockBuffer::new(Vec::new()));
    *buffer.accepts_release.lock().unwrap() = false;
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
    let summary = worker
        .reconcile_once(PreparedPassCause::Reflector, &[shard], 18_000)
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 0);
    assert_eq!(summary.drained_for_cutover, 0);
    assert_eq!(summary.drained_for_surplus, 0);
    assert_eq!(summary.skipped_no_pool, 0);
    assert!(buffer.synced_targets.lock().unwrap().is_empty());
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 0);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);

    // An already-retiring slot still advances cleanup while refills and new retirements stay blocked.
    buffer.slots.lock().unwrap().push(PreparedSlotSummary {
        sandbox_id: SandboxId("prep-retiring-1".into()),
        state: WarmSandboxState::Retiring,
        image: "example.invalid/agent:v1".into(),
        pool_id: Some("pool-agent-v1".into()),
        template_name: Some("tpl-agent".into()),
        pool_uid: Some("uid-agent".into()),
        template_uid: Some("tuid-agent".into()),
    });
    let summary = worker
        .reconcile_once(PreparedPassCause::Reflector, &[shard], 19_000)
        .await
        .unwrap();
    assert_eq!(summary.refilled, 0);
    assert_eq!(summary.aborted, 0);
    assert!(buffer.synced_targets.lock().unwrap().is_empty());
    assert_eq!(*buffer.advance_calls.lock().unwrap(), 1);
    assert_eq!(*store.refill_calls.lock().unwrap(), 0);
    assert_eq!(*adapter.claim_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);
}

#[test]
fn pending_pass_keeps_the_highest_priority_cause() {
    use PreparedPassCause::*;

    let priority = [SafetyTick, Reflector, Relay, Startup, Cutover, Consumption];
    for (index, incoming) in priority.into_iter().enumerate() {
        assert_eq!(super::merge_cause(None, incoming), incoming);
        for (pending_index, pending) in priority.into_iter().enumerate() {
            let expected = priority[index.max(pending_index)];
            assert_eq!(super::merge_cause(Some(pending), incoming), expected);
        }
    }
}

#[test]
fn prepared_pass_causes_keep_their_order_and_metric_labels() {
    use PreparedPassCause::*;

    let expected = [
        (Startup, "startup"),
        (SafetyTick, "safety_tick"),
        (Consumption, "consumption"),
        (Reflector, "reflector"),
        (Cutover, "cutover"),
        (Relay, "relay"),
    ];
    assert_eq!(PreparedPassCause::ALL, expected.map(|(cause, _)| cause));
    for (cause, label) in expected {
        assert_eq!(cause.as_str(), label);
    }
}
