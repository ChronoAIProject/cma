//! Unit tests for Op 1B `provision_pool_v2::select_and_adopt_v2`.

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
    operation_keys::DeterministicKeyTree,
    sandbox::lifecycle::{ActiveOpLease, MajorOpKind},
    warm_pool::{
        pool_shard_id, PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    },
    OutboxStatus, SandboxId, SubjectId,
};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};
use tokio::{
    sync::{watch, Notify},
    time::Instant,
};

use super::{
    deterministic_cold_pool_id, select_and_adopt_v2, ProvisionPoolV2Deps, ProvisionPoolV2Error,
    ProvisionPoolV2Request,
};
use crate::{
    agent_manager::{
        relay::{WakeAfterCommit, WorkKind},
        shard_router::{DispatchRouting, ShardRouter},
    },
    sandbox::worker::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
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
};

struct FakeStore {
    guard_outcomes: Mutex<Vec<Result<ClaimGuardReceipt, WarmPoolV2StoreError>>>,
    ensure_cold_calls: Mutex<Vec<String>>,
    adopt_calls: Mutex<usize>,
    abort_calls: Mutex<usize>,
}

impl FakeStore {
    fn new(guard_outcomes: Vec<Result<ClaimGuardReceipt, WarmPoolV2StoreError>>) -> Self {
        Self {
            guard_outcomes: Mutex::new(guard_outcomes),
            ensure_cold_calls: Mutex::new(Vec::new()),
            adopt_calls: Mutex::new(0),
            abort_calls: Mutex::new(0),
        }
    }
}

#[async_trait::async_trait]
impl WarmPoolV2Store for FakeStore {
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
        input: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        if *self.abort_calls.lock().unwrap() != 0 {
            return Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"));
        }
        let mut queue = self.guard_outcomes.lock().unwrap();
        if queue.is_empty() {
            Ok(ClaimGuardReceipt {
                claim_key: "a".repeat(64),
                claim_name: "b".repeat(48),
                pool_id: input.pool_id.clone(),
                debt_key: "debt-1".into(),
                op_id: input.ctx.lease.op_id.clone(),
                op_fence: input.ctx.lease.op_fence,
                replayed: false,
                promoted_from_preparing: false,
            })
        } else {
            queue.remove(0)
        }
    }
    async fn tx_select_pool_for_prepared_refill(
        &self,
        _: &PreparedRefillGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_commit_adoption_and_detach(
        &self,
        _: &str,
        _: &str,
        _: &OperationContext,
        authority: &DetachedHomeAuthority,
        _: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        *self.adopt_calls.lock().unwrap() += 1;
        Ok(Some(authority.pool_id.clone()))
    }
    async fn tx_commit_prepared_adoption(
        &self,
        _: &str,
        _: &str,
        _: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        unreachable!()
    }
    async fn tx_activate_pool_claim_cleanup_on_abort(
        &self,
        _: &str,
        _: Option<&str>,
        _: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError> {
        *self.abort_calls.lock().unwrap() += 1;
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
        input: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
        self.ensure_cold_calls
            .lock()
            .unwrap()
            .push(input.pool_id.clone());
        Ok(WarmPoolTargetDoc {
            target: WarmPoolTarget {
                pool_id: input.pool_id.clone(),
                shard_id: pool_shard_id(&input.pool_id),
                lane_machine: input.lane.is_machine(),
                mode: WarmPoolMode::OnDemandCold,
                status: WarmPoolStatus::Preparing,
                isolation_profile_sha256: input.isolation_profile_sha256.clone(),
                target_replicas: 0,
                operator_replicas: None,
                active_claims: 0,
                release_seq: 0,
                retire_eligible_after_ms: None,
                last_detached_at_ms: input.now_ms,
                idle_ttl_ms: input.idle_ttl_ms,
                op_lease: None,
            },
            image: input.image.clone(),
            configuration: input.configuration.clone(),
            binding: None,
            revision: 1,
            last_op_fence: 0,
            reconcile_requested: false,
            pending_admin_settlement: None,
            observed_ready_replicas: 0,
            observed_spec_replicas: 0,
            last_reconciled_at_ms: None,
            last_error: None,
            created_at_ms: input.now_ms,
            updated_at_ms: input.now_ms,
        })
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
        _: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        unreachable!()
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
    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<WarmPoolTargetDoc>, Vec<LaneReleaseDoc>), WarmPoolV2StoreError> {
        unreachable!()
    }
}

struct FakeAdapter {
    pools: Mutex<Vec<CachedPoolView>>,
    adopt_error: Mutex<Option<AdapterError>>,
    attempted_claims: Mutex<Vec<V2ClaimRequest>>,
    watch_tx: watch::Sender<u64>,
}

impl FakeAdapter {
    fn new(pools: Vec<CachedPoolView>) -> Self {
        let (watch_tx, _) = watch::channel(0);
        Self {
            pools: Mutex::new(pools),
            adopt_error: Mutex::new(None),
            attempted_claims: Mutex::new(Vec::new()),
            watch_tx,
        }
    }

    fn publish_pool(&self, view: CachedPoolView) {
        self.pools.lock().unwrap().push(view);
        let next = *self.watch_tx.borrow() + 1;
        let _ = self.watch_tx.send(next);
    }
}

#[async_trait::async_trait]
impl NativePoolControlV2Port for FakeAdapter {
    fn select_cached(&self, image: &str, lane: Option<WarmPoolLane>) -> Option<CachedPoolView> {
        self.pools
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.image == image && p.lane == lane)
            .cloned()
    }
    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView> {
        self.pools
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.pool_id == pool_id)
            .cloned()
    }
    fn watch_changed(&self) -> watch::Receiver<u64> {
        self.watch_tx.subscribe()
    }
    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority> {
        self.attempted_claims.lock().unwrap().push(req.clone());
        if let Some(error) = self.adopt_error.lock().unwrap().take() {
            return Err(error);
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
            image: "example.invalid/agent:v1".into(),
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

fn test_wake() -> (Arc<ShardRouter>, WakeAfterCommit) {
    let (router, routing) = DispatchRouting::standalone("member-a".into());
    let started = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: "member-a".into(),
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
        routing,
        "member-a".into(),
        std::array::from_fn(|_| Arc::new(Notify::new())),
    );
    (router, wake)
}

fn test_request(image: &str) -> ProvisionPoolV2Request {
    let sandbox_id = SandboxId("sbx-prov-1".into());
    let lease = ActiveOpLease::successor(
        None,
        "create:sbx-prov-1".into(),
        MajorOpKind::ProvisionSandbox,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    ProvisionPoolV2Request {
        capacity: Default::default(),
        ctx: OperationContext {
            sandbox_id: sandbox_id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox_id.as_str()),
                claim: None,
                controller: None,
            },
        },
        owner_id: SubjectId::new("acct:alice"),
        lane: WarmPoolLane::Agent,
        image: image.to_owned(),
        isolation_profile_sha256: "a".repeat(64),
        home_volume_request: HomeVolumeRequest {
            volume_id: "home-sbx-prov-1".into(),
            sandbox_id: "sbx-prov-1".into(),
            policy: HomeVolumePolicy {
                mode: HomeVolumeMode::LegacySnapshot,
                storage_class: "standard-rwo".into(),
                capacity_gib: 10,
                template_name: "tpl-default".into(),
                template_generation: "gen-1".into(),
            },
            scope: None,
        },
        custom_pool_id: None,
        #[cfg(feature = "qualification-hooks")]
        sandbox_name: "prov-1".into(),
    }
}

#[tokio::test]
async fn matching_pool_leaves_legacy_and_unprovided_native_homes_to_the_caller() {
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};

    let (_router, wake) = test_wake();
    let store = Arc::new(FakeStore::new(Vec::new()));
    let adapter = Arc::new(FakeAdapter::new(Vec::new()));
    let deps = ProvisionPoolV2Deps::new(store.clone(), adapter, wake, "member-a", "deploy-a");
    let (provider, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());

    for mode in [
        HomeVolumeMode::LegacySnapshot,
        HomeVolumeMode::NativeVctFullHomeV2,
    ] {
        let mut request = test_request("example.invalid/agent:v1");
        request.home_volume_request.policy.mode = mode;
        assert!(request
            .adopt_matching_pool(&deps, &provider)
            .await
            .unwrap()
            .is_none());
    }
    assert!(store.ensure_cold_calls.lock().unwrap().is_empty());
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn warm_hit_selects_from_cache_and_adopts_with_zero_cold_ensure() {
    let (_router, wake) = test_wake();
    let warm_notify = wake.lane_notify(WorkKind::WarmPool);
    let store = Arc::new(FakeStore::new(Vec::new()));
    let adapter = Arc::new(FakeAdapter::new(vec![CachedPoolView {
        pool_id: "pool-warm-1".into(),
        template_name: "tpl-warm".into(),
        pool_uid: None,
        template_uid: None,
        image: "example.invalid/agent:v1".into(),
        lane: Some(WarmPoolLane::Agent),
        mode: WarmPoolMode::LaneDefault,
        spec_replicas: 2,
        ready_replicas: 2,
        op_fence: 1,
        observed_at_ms: 1_000,
    }]));
    let deps = ProvisionPoolV2Deps::new(store.clone(), adapter, wake, "member-a", "deploy-a");

    let out = select_and_adopt_v2(&deps, &test_request("example.invalid/agent:v1"))
        .await
        .unwrap();
    assert_eq!(out.pool_id, "pool-warm-1");
    assert!(store.ensure_cold_calls.lock().unwrap().is_empty());
    assert_eq!(*store.adopt_calls.lock().unwrap(), 1);
    assert!(warm_notify.notified().now_or_never().is_some());
}

#[tokio::test]
async fn cold_miss_ensures_target_and_waits_for_watch_notification() {
    let (_router, wake) = test_wake();
    let store = Arc::new(FakeStore::new(Vec::new()));
    let adapter = Arc::new(FakeAdapter::new(Vec::new()));
    let deps =
        ProvisionPoolV2Deps::new(store.clone(), adapter.clone(), wake, "member-a", "deploy-a");
    let expected_cold_id = deterministic_cold_pool_id(
        "deploy-a",
        WarmPoolLane::Agent,
        "example.invalid/custom:v9",
        &"a".repeat(64),
        0,
    );

    let publisher_adapter = adapter.clone();
    let cold_id_clone = expected_cold_id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        publisher_adapter.publish_pool(CachedPoolView {
            pool_id: cold_id_clone,
            template_name: "tpl-cold".into(),
            pool_uid: None,
            template_uid: None,
            image: "example.invalid/custom:v9".into(),
            lane: Some(WarmPoolLane::Agent),
            mode: WarmPoolMode::OnDemandCold,
            spec_replicas: 0,
            ready_replicas: 0,
            op_fence: 1,
            observed_at_ms: 1_500,
        });
    });

    let out = select_and_adopt_v2(&deps, &test_request("example.invalid/custom:v9"))
        .await
        .unwrap();
    assert_eq!(out.pool_id, expected_cold_id);
    assert_eq!(
        store.ensure_cold_calls.lock().unwrap().as_slice(),
        &[expected_cold_id]
    );
    assert_eq!(*store.adopt_calls.lock().unwrap(), 1);
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// Creates that select an already visible cold pool from
/// the cache each emit their own `wpv2.cold_definition_ready`, with the
/// pool's config digest and their observation clock, as a Create that waited
/// for the pool does. A warm hit emits none.
#[tokio::test]
async fn every_create_selecting_a_cached_cold_pool_emits_its_definition_event() {
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(output.clone())
        .finish();
    let _capture = tracing::subscriber::set_default(subscriber);
    let (_router, wake) = test_wake();
    let store = Arc::new(FakeStore::new(Vec::new()));
    let digest = "c".repeat(64);
    let cold = CachedPoolView {
        pool_id: digest.clone(),
        template_name: "tpl-cold".into(),
        pool_uid: None,
        template_uid: None,
        image: "example.invalid/custom:v9".into(),
        lane: Some(WarmPoolLane::Agent),
        mode: WarmPoolMode::OnDemandCold,
        spec_replicas: 0,
        ready_replicas: 0,
        op_fence: 1,
        observed_at_ms: 1_500,
    };
    let warm = CachedPoolView {
        pool_id: "pool-warm-1".into(),
        image: "example.invalid/agent:v1".into(),
        mode: WarmPoolMode::LaneDefault,
        spec_replicas: 1,
        ready_replicas: 1,
        ..cold.clone()
    };
    let adapter = Arc::new(FakeAdapter::new(vec![cold, warm]));
    let deps = ProvisionPoolV2Deps::new(store.clone(), adapter, wake, "member-a", "deploy-a");
    let mut requests: Vec<_> = (0..10)
        .map(|n| {
            let mut req = test_request("example.invalid/custom:v9");
            req.ctx.lease.op_id = format!("create:sbx-cold-{n}");
            req
        })
        .collect();
    let mut warm_create = test_request("example.invalid/agent:v1");
    warm_create.ctx.lease.op_id = "create:sbx-warm".into();
    requests.push(warm_create);

    let creates = requests.iter().map(|req| select_and_adopt_v2(&deps, req));
    let selected: Vec<_> = futures_util::future::join_all(creates)
        .await
        .into_iter()
        .map(|out| out.unwrap().pool_id)
        .collect();
    assert!(selected[..10].iter().all(|pool| *pool == digest));
    assert_eq!(selected[10], "pool-warm-1");
    assert!(store.ensure_cold_calls.lock().unwrap().is_empty());

    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let events: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("wpv2.cold_definition_ready"))
        .collect();
    assert_eq!(events.len(), 10, "{text}");
    let mut op_ids: Vec<&str> = events
        .iter()
        .map(|event| {
            assert!(event.contains(&format!("config_sha256={digest}")));
            assert!(event.contains("definition_selection=\"cached_selection\""));
            assert!(event.contains("observed_at_ms="));
            assert!(event.contains("observed_mono_ns="));
            event
                .split_whitespace()
                .find_map(|field| field.strip_prefix("op_id="))
                .unwrap()
        })
        .collect();
    op_ids.sort_unstable();
    let mut expected: Vec<String> = (0..10).map(|n| format!("create:sbx-cold-{n}")).collect();
    expected.sort_unstable();
    assert_eq!(op_ids, expected);
}

#[tokio::test]
async fn claim_and_adopt_once_ownership_conflict_activates_outbox_cleanup() {
    let detail = "claim identity changed";
    assert_claim_abort_activates_outbox_cleanup(
        AdapterError::OperationIdentityConflict(detail.into()),
        detail,
    )
    .await;
}

#[tokio::test]
async fn claim_and_adopt_once_closed_create_dispatch_activates_outbox_cleanup() {
    for detail in [
        "Create provider request was not sent after three attempts",
        "provider refused the original Create POST",
    ] {
        assert_claim_abort_activates_outbox_cleanup(AdapterError::Rejected(detail.into()), detail)
            .await;
    }
}

async fn assert_claim_abort_activates_outbox_cleanup(error: AdapterError, detail: &str) {
    let (_router, wake) = test_wake();
    let outbox_notify = wake.lane_notify(WorkKind::Outbox);
    let store = Arc::new(FakeStore::new(Vec::new()));
    let adapter = Arc::new(FakeAdapter::new(vec![CachedPoolView {
        pool_id: "pool-warm-2".into(),
        template_name: "tpl-warm".into(),
        pool_uid: None,
        template_uid: None,
        image: "example.invalid/agent:v1".into(),
        lane: Some(WarmPoolLane::Agent),
        mode: WarmPoolMode::LaneDefault,
        spec_replicas: 1,
        ready_replicas: 1,
        op_fence: 1,
        observed_at_ms: 1_000,
    }]));
    *adapter.adopt_error.lock().unwrap() = Some(error);
    let deps =
        ProvisionPoolV2Deps::new(store.clone(), adapter.clone(), wake, "member-a", "deploy-a");

    let err = select_and_adopt_v2(&deps, &test_request("example.invalid/agent:v1"))
        .await
        .unwrap_err();
    assert_eq!(err, ProvisionPoolV2Error::Fatal(detail.into()));
    assert_eq!(adapter.attempted_claims.lock().unwrap().len(), 1);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);
    assert_eq!(*store.abort_calls.lock().unwrap(), 1);
    assert!(outbox_notify.notified().now_or_never().is_some());
}

#[test]
fn only_a_closed_or_foreign_claim_is_cleaned_up() {
    use cma_pools::provision_route::FailedAdoption;
    use layer3_adapter::{
        agent_sandbox::{
            NativeClaimGuardReason, RuntimeCapacityFailure, RuntimeCapacityReason,
            RuntimePermitKind, RuntimeWorkloadClass,
        },
        wire::v4::InitializeWorkspaceFailureEvidence,
        AgentSkillUpgradeRefusal, RuntimeContractMismatch, RuntimeStartupFailure,
        RuntimeStartupFailureClass, RuntimeTargetStartupExit,
    };

    let end = |error: &AdapterError| match super::adoption_end(error) {
        FailedAdoption::CleanUp(detail) => Some(detail.to_owned()),
        FailedAdoption::KeepClaim => None,
    };
    let exhausted = "Create provider request was not sent after three attempts";
    let refused = "provider refused the original Create POST";
    for (error, detail) in [
        (
            AdapterError::OperationIdentityConflict("foreign".into()),
            "foreign",
        ),
        (AdapterError::Rejected(exhausted.into()), exhausted),
        (AdapterError::Rejected(refused.into()), refused),
    ] {
        assert_eq!(end(&error).as_deref(), Some(detail));
    }
    for error in [
        AdapterError::Rejected("another refusal".into()),
        AdapterError::PromptNotWritten(refused.into()),
        AdapterError::InputAuthorityUnavailable(refused.into()),
        AdapterError::Unavailable(refused.into()),
        AdapterError::DesktopStarting,
        AdapterError::DesktopFailed,
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
        AdapterError::InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence {
            rt_op_id: "workspace-op".into(),
            workspace_id: "wks_test".into(),
            name: "project".into(),
            authority_fence: 9,
            reason: refused.into(),
        }),
        AdapterError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift,
        AdapterError::NativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift,
        AdapterError::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim,
        AdapterError::NativePoolDrainAttachedMember,
        AdapterError::NativePoolDefinitionAbsent {
            pool: true,
            template: false,
        },
        AdapterError::AccessRevoked,
        AdapterError::StaleFence { current_fence: 2 },
        AdapterError::SkillUpgradeRefused(AgentSkillUpgradeRefusal::Modified),
        AdapterError::RuntimeLedgerHold(refused.into()),
        AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
            RuntimeStartupFailureClass::ExitedBeforeServing,
            3,
        )),
        AdapterError::AtCapacity(refused.into()),
        AdapterError::TransactionCleanupCapacityExhausted,
        AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
            kind: RuntimePermitKind::Request,
            class: RuntimeWorkloadClass::Ordinary,
            reason: RuntimeCapacityReason::Exhausted,
        }),
        AdapterError::Unsupported(refused.into()),
        AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
            image: "fixture".into(),
            expected: "4".into(),
            found: None,
        }),
        AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
            sandbox_uid: "fixture-sandbox".into(),
            pod_uid: "fixture-pod".into(),
            generation: 1,
            target_image: "fixture".into(),
            container_id: "fixture-container".into(),
            exit_code: 1,
            reason: None,
        }),
    ] {
        assert_eq!(end(&error), None, "{error:?}");
    }
}

#[tokio::test]
async fn claim_and_adopt_once_retry_keeps_custody_open() {
    let (_router, wake) = test_wake();
    let outbox_notify = wake.lane_notify(WorkKind::Outbox);
    let store = Arc::new(FakeStore::new(Vec::new()));
    let req = test_request("example.invalid/agent:v1");
    let adapter = Arc::new(FakeAdapter::new(vec![CachedPoolView {
        pool_id: "pool-warm-2".into(),
        template_name: "tpl-warm".into(),
        pool_uid: None,
        template_uid: None,
        image: req.image.clone(),
        lane: Some(req.lane),
        mode: WarmPoolMode::LaneDefault,
        spec_replicas: 1,
        ready_replicas: 1,
        op_fence: 1,
        observed_at_ms: 1_000,
    }]));
    *adapter.adopt_error.lock().unwrap() =
        Some(AdapterError::Unavailable("status update conflict".into()));
    let deps =
        ProvisionPoolV2Deps::new(store.clone(), adapter.clone(), wake, "member-a", "deploy-a");

    assert!(matches!(
        select_and_adopt_v2(&deps, &req).await,
        Err(ProvisionPoolV2Error::Retryable(detail)) if detail.contains("status update conflict")
    ));
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);
    assert!(outbox_notify.notified().now_or_never().is_none());

    *adapter.adopt_error.lock().unwrap() = Some(AdapterError::Rejected(
        "provider did not confirm the annotation".into(),
    ));
    assert!(matches!(
        select_and_adopt_v2(&deps, &req).await,
        Err(ProvisionPoolV2Error::Retryable(detail)) if detail.contains("did not confirm")
    ));
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 0);

    let adopted = select_and_adopt_v2(&deps, &req).await.unwrap();
    assert_eq!(adopted.pool_id, "pool-warm-2");
    assert_eq!(*store.abort_calls.lock().unwrap(), 0);
    assert_eq!(*store.adopt_calls.lock().unwrap(), 1);
    let claims = adapter.attempted_claims.lock().unwrap();
    assert_eq!(claims.len(), 3);
    assert!(claims.iter().all(|claim| claim == &claims[0]));
}
