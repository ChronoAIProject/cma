use std::sync::Arc;

use layer2_core::{
    operation_keys::DeterministicKeyTree,
    warm_pool::{pool_shard_id, WarmPoolLane, WarmPoolMode, WarmPoolStatus},
};
use layer3_adapter::{
    agent_sandbox::{
        AgentSandboxConfig, MockNativePoolControlV2, NativePoolConfiguration, V2ClaimFence,
    },
    runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL,
    AdapterError, HomeVolumeMode, HomeVolumeRequest,
};

use super::super::{
    bridge::Layer3PoolControlBridge,
    ports::PoolControl,
    reconciler::{PoolStep, PoolTargetReconciler},
};
use super::{
    fake_store::FakeStore,
    fakes::{target, FakeWake, MEMBER},
    NOW,
};
use crate::store::warm_pools_v2::{
    adapter_contract::{ClaimAuthority, V2ClaimRequest},
    layer3_bridge::Layer3WarmPoolBridge,
};

#[tokio::test]
async fn terminating_template_holds_zero_target_while_claim_is_active() {
    let lane = WarmPoolLane::Agent;
    let mut record = target(
        lane,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        0,
    );
    let config = AgentSandboxConfig {
        namespace: record.configuration.namespace.clone(),
        deployment: record.configuration.deployment.clone(),
        runtime_class: None,
        service_account: record.configuration.pod_policy.service_account.clone(),
        image_pull_secrets: Vec::new(),
        template_network_policy: None,
        template_fs_group_change_policy: None,
        native_claim_guard_enabled: false,
        native_resume_placement_enabled: false,
        runtime_startup_breaker_enabled: false,
        control_key: "a".repeat(32),
    };
    let mut spec = record.configuration.spec.clone();
    spec.image = layer3_adapter::released_image(spec.image.uri);
    spec.image
        .labels
        .insert(RUNTIME_HOME_LAYOUT_LABEL.into(), "2".into());
    spec.home.mode = HomeVolumeMode::NativeVctFullHomeV2;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();

    let provider = Arc::new(MockNativePoolControlV2::new(
        &config.namespace,
        &config.deployment,
    ));
    let view = provider.seed_watched_terminating_template(&config, &spec);
    assert!(!view.deleting);
    assert!(view.template_deleting);
    let binding = view.status.binding;
    let pool_id = binding.config_sha256.clone();
    record.target.pool_id = pool_id.clone();
    record.target.shard_id = pool_shard_id(&pool_id);
    record.target.active_claims = 1;
    record.last_op_fence = 7;
    record.configuration = NativePoolConfiguration {
        spec: spec.clone(),
        pod_policy: binding.pod_policy.clone(),
        namespace: config.namespace,
        deployment: config.deployment,
        config_sha256: pool_id.clone(),
    };
    record.binding = Some(binding.clone());

    let control = Arc::new(Layer3PoolControlBridge::new(provider.clone()));
    let observed = control
        .observe(&pool_id)
        .expect("pool replicas remain observable");
    assert!(observed.deleting && observed.observed);
    assert_eq!((observed.desired_replicas, observed.ready_replicas), (2, 2));
    assert_eq!(observed.op_fence, Some(7));
    let store = Arc::new(FakeStore::default());
    store.insert(record);
    let reconciler =
        PoolTargetReconciler::new(store.clone(), control, Arc::new(FakeWake::default()));
    assert_eq!(
        reconciler
            .reconcile(&store.target(&pool_id), &[], MEMBER, NOW)
            .await
            .unwrap(),
        PoolStep::WaitingForClaims,
    );
    assert!(provider.reconcile_calls().is_empty());

    let claims = Layer3WarmPoolBridge::new(provider.clone()).into_port();
    assert!(claims.select_cached(&spec.image.uri, Some(lane)).is_none());
    assert!(claims.get_cached(&pool_id).is_none());
    let key = DeterministicKeyTree::new("sbx-test", "claim-op", 1);
    let request = V2ClaimRequest {
        wait_for_member_ready: true,
        sandbox_id: "sbx-test".into(),
        pool_id: pool_id.clone(),
        template_name: binding.template_name,
        authority: ClaimAuthority {
            pool_id,
            sandbox_id: "sbx-test".into(),
            fence: V2ClaimFence {
                op_id: "claim-op".into(),
                op_fence: 1,
                claim_key: key.pool_claim_lease_key().to_string(),
                claim_name: DeterministicKeyTree::pool_claim_name("cma-test", "sbx-test", 1),
            },
        },
        home_volume_request: HomeVolumeRequest {
            volume_id: "home-test".into(),
            sandbox_id: "sbx-test".into(),
            policy: spec.home,
            scope: None,
        },
        runtime_generation: 1,
    };
    assert!(matches!(
        claims.claim_and_adopt_once(&request).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert!(provider.claim_calls().is_empty());
}
