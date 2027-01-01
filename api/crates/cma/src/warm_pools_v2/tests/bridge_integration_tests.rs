//! Integration tests for provider operations (`MockNativePoolControlV2`),
//! durable cleanup and wake routing (`Layer3WarmPoolBridge`, `NativePoolCleanupBridge`, `WakeAfterCommit`),
//! and pool reconciliation (`Layer3PoolControlBridge`, `PoolTargetReconciler`, `PoolWake`).

use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt as _;
use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    },
    operation_keys::DeterministicKeyTree,
    warm_pool::{pool_shard_id, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget},
};
use layer3_adapter::{
    agent_sandbox::{
        MockNativePoolControlV2, NativePoolConfiguration, NativePoolControlV2, NativePoolPodPolicy,
        NativePoolSpec, PoolReconcileTrace,
    },
    AdapterError, HomeVolumeRequest,
};
use tokio::{sync::Notify, time::Instant};

use super::super::bridge::Layer3PoolControlBridge;
use super::super::ports::{PoolControl, PoolControlError, PoolReconcile, PoolWake};
use super::super::reconciler::{PoolStep, PoolTargetReconciler};
use super::fake_store::{record_for, FakeStore};
use super::fakes::{image, isolation, spec, FakeWake, MEMBER};
use super::NOW;
use crate::{
    agent_manager::{
        relay::{PreparedPickup, WakeAfterCommit, WorkKind},
        shard_router::DispatchRouting,
    },
    outbox::pool_claim_cleanup::{NativePoolCleanupBridge, PoolClaimCleanupPort},
    store::native_prepared::{PreparedCommit, PreparedConsumption, PreparedConsumptionSink},
    store::warm_pools_v2::{
        adapter_contract::{
            AbortedClaimAbsence, ClaimAuthority, NativePoolControlV2Port, V2ClaimRequest,
        },
        layer3_bridge::{normalize_k8s_claim_name, Layer3WarmPoolBridge},
    },
};

fn real_spec(lane: WarmPoolLane, version: u32) -> NativePoolSpec {
    let mut pool_spec = spec(&image(lane, version), 1000, 1024);
    pool_spec.image = layer3_adapter::released_image(pool_spec.image.uri);
    pool_spec.home.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
    pool_spec.home.template_name.clear();
    pool_spec.home.template_generation.clear();
    pool_spec
}

fn real_config(
    namespace: &str,
    deployment: &str,
    pool_spec: NativePoolSpec,
) -> NativePoolConfiguration {
    let pod_policy = NativePoolPodPolicy {
        runtime_class: None,
        service_account: "cma-sandbox".into(),
        image_pull_secrets: Vec::new(),
        template_network_policy: None,
        fs_group_change_policy: None,
    };
    let config_sha256 = layer3_adapter::provider_request_digest(&(
        "native-pool-v1",
        namespace,
        deployment,
        &pod_policy.runtime_class,
        &pod_policy.service_account,
        &pod_policy.image_pull_secrets,
        &pool_spec,
    ))
    .unwrap();
    NativePoolConfiguration {
        spec: pool_spec,
        pod_policy,
        namespace: namespace.into(),
        deployment: deployment.into(),
        config_sha256,
    }
}

#[tokio::test]
async fn layer3_pool_control_bridge_reconciles_defends_aba_fence_and_retires_in_three_o1_steps() {
    let mock = Arc::new(MockNativePoolControlV2::new("cma-test", "cma-test"));
    let control: Arc<dyn PoolControl> = Arc::new(Layer3PoolControlBridge::new(mock.clone()));
    let store = Arc::new(FakeStore::default());
    let wake = Arc::new(FakeWake::default());
    let reconciler = PoolTargetReconciler::new(store.clone(), control.clone(), wake);

    let cfg = real_config("cma-test", "cma-test", real_spec(WarmPoolLane::Agent, 1));
    let pool_id = cfg.config_sha256.clone();
    store.insert(record_for(
        WarmPoolTarget {
            pool_id: pool_id.clone(),
            shard_id: pool_shard_id(&pool_id),
            lane_machine: false,
            mode: WarmPoolMode::LaneDefault,
            status: WarmPoolStatus::Preparing,
            isolation_profile_sha256: isolation(),
            target_replicas: 2,
            operator_replicas: Some(2),
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: NOW,
            idle_ttl_ms: None,
            op_lease: None,
        },
        cfg.clone(),
    ));

    // Initial reconcile creates the pool at fence 1, then activates Preparing -> Active.
    let mut lane = layer2_core::warm_pool::LaneRelease::bootstrap(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some(pool_id.clone());
    lane.active_image = Some(cfg.spec.image.uri.clone());
    let step1 = reconciler
        .reconcile(&store.target(&pool_id), &[], MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(step1, PoolStep::Converged);
    let step2 = reconciler
        .reconcile(&store.target(&pool_id), &[lane], MEMBER, NOW + 10)
        .await
        .unwrap();
    assert_eq!(step2, PoolStep::Activated);
    assert_eq!(control.observe(&pool_id).unwrap().desired_replicas, 2);

    let mut stored = store.target(&pool_id).binding.unwrap();
    assert!(
        control
            .observe_with_binding(&pool_id, Some(&stored))
            .unwrap()
            .matches_binding
    );
    stored.template_uid.push_str("-replacement");
    assert!(
        !control
            .observe_with_binding(&pool_id, Some(&stored))
            .unwrap()
            .matches_binding
    );

    // Resize to 4 advances fence to 2; a late replay with stale fence 1 is refused.
    store
        .state()
        .targets
        .get_mut(&pool_id)
        .unwrap()
        .target
        .target_replicas = 4;
    let step3 = reconciler
        .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 20)
        .await
        .unwrap();
    assert_eq!(step3, PoolStep::Converged);
    assert_eq!(control.observe(&pool_id).unwrap().op_fence, Some(2));

    let stale = control
        .reconcile(
            &PoolReconcile {
                pool_id: pool_id.clone(),
                configuration: cfg.clone(),
                target_replicas: 2,
                op_id: "stale-op".into(),
                op_fence: 1,
                release_seq: 1,
            },
            &mut PoolReconcileTrace::default(),
        )
        .await;
    assert_eq!(stale, Err(PoolControlError::Superseded));

    // A terminating provider pool can still have replicas and live claims.
    // Its observation must keep the zero-target resize waiting.
    let live = mock.get_cached_pool(&pool_id).unwrap();
    let mut deleting = live.clone();
    deleting.deleting = true;
    mock.seed_pool(deleting);
    let observation = control.observe(&pool_id).unwrap();
    assert!(observation.deleting);
    assert!(observation.observed);
    assert_eq!(observation.desired_replicas, 4);
    assert_eq!(observation.ready_replicas, 4);
    assert_eq!(observation.op_fence, Some(2));
    let mut zero_target = store.target(&pool_id);
    zero_target.target.target_replicas = 0;
    zero_target.target.active_claims = 1;
    let reconcile_calls = mock.reconcile_calls().len();
    assert_eq!(
        reconciler
            .reconcile(&zero_target, &[], MEMBER, NOW + 29)
            .await
            .unwrap(),
        PoolStep::WaitingForClaims
    );
    assert_eq!(mock.reconcile_calls().len(), reconcile_calls);
    mock.seed_pool(live);

    // Drain to 0, transition to Removing, and execute 3-step O(1) retirement with 0 LISTs.
    {
        let mut guard = store.state();
        let rec = guard.targets.get_mut(&pool_id).unwrap();
        rec.target.status = WarmPoolStatus::Draining;
        rec.target.target_replicas = 0;
        rec.target.retire_eligible_after_ms = Some(NOW + 30);
    }
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 30)
            .await
            .unwrap(),
        PoolStep::Converged
    );
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 31)
            .await
            .unwrap(),
        PoolStep::Removing
    );
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 32)
            .await
            .unwrap(),
        PoolStep::WaitingForProvider
    );
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 33)
            .await
            .unwrap(),
        PoolStep::WaitingForProvider
    );
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW + 34)
            .await
            .unwrap(),
        PoolStep::Retired
    );
    assert_eq!(
        store.target(&pool_id).target.status,
        WarmPoolStatus::Retired
    );
    assert_eq!(mock.list_calls(), 0);
}

#[tokio::test]
async fn layer3_warm_pool_bridge_normalizes_claim_name_and_enforces_claim_key_on_cleanup() {
    let mock = Arc::new(MockNativePoolControlV2::new("cma-test", "cma-test"));
    let wp3_control = Layer3PoolControlBridge::new(mock.clone());
    let wp2_port: Arc<dyn NativePoolControlV2Port> =
        Layer3WarmPoolBridge::new(mock.clone()).into_port();
    let cleanup: Arc<dyn PoolClaimCleanupPort> = NativePoolCleanupBridge::port(wp2_port.clone());

    let pool_spec = real_spec(WarmPoolLane::Agent, 2);
    let cfg = real_config("cma-test", "cma-test", pool_spec.clone());
    let binding = wp3_control
        .reconcile(
            &PoolReconcile {
                pool_id: cfg.config_sha256.clone(),
                configuration: cfg.clone(),
                target_replicas: 2,
                op_id: "op-init".into(),
                op_fence: 1,
                release_seq: 1,
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

    // Zero-HTTP cache select finds the newly reconciled pool.
    let cached = wp2_port
        .select_cached(&pool_spec.image.uri, Some(WarmPoolLane::Agent))
        .expect("cached pool visible through Layer3WarmPoolBridge");
    assert_eq!(cached.pool_id, cfg.config_sha256);
    assert_eq!(cached.template_name, binding.template_name);

    // The adapter adds the `cma-claim-` prefix to the stored 48-digit hexadecimal claim name.
    let bare_claim_name = DeterministicKeyTree::pool_claim_name("cma-test", "sbx-bridge-1", 1);
    // The claim fence derives its lease key from the claiming operation (op-claim-1, fence 1).
    let claim_key = DeterministicKeyTree::new("sbx-bridge-1", "op-claim-1", 1)
        .pool_claim_lease_key()
        .to_string();
    let full_claim_name = normalize_k8s_claim_name(&bare_claim_name);
    assert!(full_claim_name.starts_with("cma-claim-"));

    let mut request = V2ClaimRequest {
        wait_for_member_ready: true,
        sandbox_id: "sbx-bridge-1".into(),
        pool_id: cfg.config_sha256.clone(),
        template_name: binding.template_name.clone(),
        authority: ClaimAuthority {
            pool_id: cfg.config_sha256.clone(),
            sandbox_id: "sbx-bridge-1".into(),
            fence: layer3_adapter::agent_sandbox::V2ClaimFence {
                op_id: "op-claim-1".into(),
                op_fence: 1,
                claim_key: claim_key.clone(),
                claim_name: bare_claim_name.clone(),
            },
        },
        home_volume_request: HomeVolumeRequest {
            volume_id: "home-bridge-1".into(),
            sandbox_id: "sbx-bridge-1".into(),
            policy: pool_spec.home.clone(),
            scope: None,
        },
        runtime_generation: 1,
    };
    let mut wrong_pool = request.clone();
    wrong_pool.authority.pool_id = "other-pool".into();
    let mut wrong_sandbox = request.clone();
    wrong_sandbox.authority.sandbox_id = "other-sandbox".into();
    let mut wrong_home = request.clone();
    wrong_home.home_volume_request.sandbox_id = "other-home-sandbox".into();
    for wrong in [wrong_pool, wrong_sandbox, wrong_home] {
        assert!(matches!(
            wp2_port.claim_and_adopt_once(&wrong).await,
            Err(AdapterError::Rejected(_))
        ));
    }
    assert!(mock.claim_calls().is_empty());

    let authority = wp2_port.claim_and_adopt_once(&request).await.unwrap();
    request.authority.fence.claim_name = full_claim_name.clone();
    let replay = wp2_port.claim_and_adopt_once(&request).await.unwrap();
    assert_eq!(replay, authority);
    assert_eq!(authority.claim_name, full_claim_name);
    assert_eq!(authority.pool_id, cfg.config_sha256);

    let live = mock.get_cached_pool(&cfg.config_sha256).unwrap();
    let mut deleting = live.clone();
    deleting.deleting = true;
    mock.seed_pool(deleting);
    assert!(wp2_port
        .select_cached(&pool_spec.image.uri, Some(WarmPoolLane::Agent))
        .is_none());
    assert!(wp2_port.get_cached(&cfg.config_sha256).is_none());
    let claim_calls = mock.claim_calls().len();
    assert!(matches!(
        wp2_port.claim_and_adopt_once(&request).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(mock.claim_calls().len(), claim_calls);
    mock.seed_pool(live);

    // Aborted-claim cleanup forwards expected_claim_key and fails closed on mismatch.
    mock.set_claim_termination_polls(&full_claim_name, 1);
    let wrong_key = "0".repeat(64);
    let empty_cp = layer3_adapter::agent_sandbox::AbortedClaimCheckpoint::default();
    assert!(matches!(
        cleanup
            .delete_aborted_claim_and_confirm_absent(&bare_claim_name, &wrong_key, &empty_cp)
            .await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(
        cleanup
            .delete_aborted_claim_and_confirm_absent(&bare_claim_name, &claim_key, &empty_cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    assert!(matches!(
        cleanup
            .delete_aborted_claim_and_confirm_absent(&bare_claim_name, &claim_key, &empty_cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::ConfirmedAbsent { evidence_id }
            if evidence_id.starts_with(&format!("k8s-claim-absent:{full_claim_name}"))
    ));
    assert_eq!(mock.list_calls(), 0);
}

#[test]
fn wake_after_commit_implements_pool_wake_for_warm_pool_and_prepared_buffer_lanes() {
    let (router, routing) = DispatchRouting::standalone(MEMBER.into());
    let started = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: MEMBER.into(),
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
        MEMBER.into(),
        std::array::from_fn(|_| Arc::new(Notify::new())),
    );
    let warm_pool = wake.lane_notify(WorkKind::WarmPool);
    let prepared = wake.lane_notify(WorkKind::PreparedBuffer);

    PoolWake::pool_committed(&wake, "pool-1");
    assert!(warm_pool.notified().now_or_never().is_some());
    assert!(prepared.notified().now_or_never().is_none());

    PoolWake::lane_committed(&wake, WarmPoolLane::Machine);
    assert!(warm_pool.notified().now_or_never().is_some());

    let agent = [WarmPoolLane::Agent.shard_id()];
    let machine = [WarmPoolLane::Machine.shard_id()];
    PoolWake::prepared_cutover(&wake, WarmPoolLane::Agent);
    assert!(prepared.notified().now_or_never().is_some());
    assert!(wake.prepared_pickup(&agent).cutover);
    assert_eq!(wake.prepared_pickup(&agent), PreparedPickup::default());

    // Two committed consumptions coalesce into one wake and keep both receipts.
    let consumption = |id: &str| PreparedConsumption {
        operation_id: format!("op-{id}"),
        reservation_id: id.into(),
        sandbox_id: id.into(),
        lane: WarmPoolLane::Agent,
        commit: PreparedCommit::Confirmed,
    };
    PreparedConsumptionSink::committed(&wake, consumption("sb-1"));
    PreparedConsumptionSink::committed(&wake, consumption("sb-2"));
    assert!(prepared.notified().now_or_never().is_some());
    assert!(prepared.notified().now_or_never().is_none());
    // A pass that does not own the Agent lane is credited nothing and wakes nothing.
    assert!(wake.prepared_pickup(&machine).consumptions.is_empty());
    assert!(prepared.notified().now_or_never().is_none());
    let pickup = wake.prepared_pickup(&agent);
    assert!(!pickup.cutover);
    let handed: Vec<_> = pickup
        .consumptions
        .iter()
        .map(|receipt| receipt.consumption.clone())
        .collect();
    assert_eq!(handed, vec![consumption("sb-1"), consumption("sb-2")]);
    assert_ne!(
        pickup.consumptions[0].wake_id,
        pickup.consumptions[1].wake_id
    );
    // Both receipts carry this process's commit clock: a same-process pickup.
    let identity = cma_core_store::process_evidence::process();
    for receipt in &pickup.consumptions {
        assert_eq!(receipt.origin.incarnation, identity.incarnation);
        assert!(receipt.origin.committed_mono_ns.is_some());
        assert_eq!(receipt.origin.relayed_by, None);
    }
    assert!(wake.prepared_pickup(&agent).consumptions.is_empty());
}
