//! Contract tests for deployment-scoped static `NetworkPolicy` decoupling and
//! for reviving a Sandbox after its pool retires.
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::fixture::{prefix, Fixture};
use super::fixture_watch::NETPOL_PREFIX;
use super::home_tests::{MEMBER, VOLUME};
use super::network_policy_tests::policy;
use super::runtime_tests;
use super::tests::{request, spec};
use super::{
    isolation_profile_sha256, model, static_network_policy_name,
    unrestricted_isolation_profile_sha256, v2_claim_name, NativePoolControlV2, NativePoolPodPolicy,
    NativePoolSpec, PoolFenceMetadata, PoolReconcileSpec, PoolReconcileTrace, PoolReflectorCache,
    PoolRemovalStatus, ProviderWrite, V2ClaimFence, V2ClaimRequest,
    STATIC_NETPOL_DIGEST_ANNOTATION, STATIC_NETPOL_LABEL,
};
use crate::{AdapterError, HomeVolumeMode};

fn v2_spec() -> NativePoolSpec {
    let mut s = spec();
    s.home.mode = HomeVolumeMode::NativeVctFullHomeV2;
    s.home.template_name.clear();
    s.home.template_generation.clear();
    s.image.labels.insert(
        cma_runtime_wire::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        "2".into(),
    );
    s
}

#[test]
fn static_netpol_digests_and_names_are_deterministic_and_dns_safe() {
    let p1 = policy("10.254.0.0/16");
    let p2 = policy("10.42.0.0/16");
    let sha1 = isolation_profile_sha256(&p1).unwrap();
    let sha2 = isolation_profile_sha256(&p2).unwrap();
    let unrestricted = unrestricted_isolation_profile_sha256();
    for sha in [&sha1, &sha2, &unrestricted] {
        assert_eq!(sha.len(), 64);
        assert!(cma_runtime_wire::provider_finality::digest(sha));
    }
    assert_ne!(sha1, sha2);
    assert_ne!(sha1, unrestricted);
    let name = static_network_policy_name(&sha1).unwrap();
    assert_eq!(name, format!("cma-netpol-{}", &sha1[..48]));
    assert!(super::super::model::dns_label(&name));
    assert!(static_network_policy_name("not-a-digest").is_err());
}

/// The guarded NetworkPolicy POST goes through the
/// normal retry-enabled client exactly once. Its first answer is a 504 that
/// client retries for other requests, with a definitive 201 waiting for any
/// resend: one POST, nothing created, and the create stays unanswered in the
/// trace, which keeps the controller's permit. A definitive first answer
/// answers it, so the permit settles normally.
#[tokio::test]
async fn a_guarded_network_policy_post_is_sent_once_and_a_504_stays_unanswered() {
    let fixture = Fixture::new().await;
    let p = policy("10.254.0.0/16");
    let name = static_network_policy_name(&isolation_profile_sha256(&p).unwrap()).unwrap();
    let post = format!("POST {NETPOL_PREFIX}");
    let posts = |fixture: &Fixture| {
        let state = fixture.state.lock().unwrap();
        state.calls.iter().filter(|(call, _)| *call == post).count()
    };
    let timeout = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"Timeout","message":"timeout","code":504});
    fixture
        .state
        .lock()
        .unwrap()
        .write_replies
        .push_back((post.clone(), 504, timeout));

    let mut trace = PoolReconcileTrace::default();
    let sent = fixture
        .client
        .ensure_static_network_policy(&p, &mut trace)
        .await;
    assert!(sent.is_err());
    assert_eq!(posts(&fixture), 1);
    assert_eq!(trace.writes_attempted, [ProviderWrite::NetworkPolicyCreate]);
    assert_eq!(
        trace.creates_unanswered,
        [ProviderWrite::NetworkPolicyCreate]
    );
    let row = format!("{NETPOL_PREFIX}/{name}");
    assert!(!fixture.state.lock().unwrap().rows.contains_key(&row));

    let mut trace = PoolReconcileTrace::default();
    let sent = fixture
        .client
        .ensure_static_network_policy(&p, &mut trace)
        .await;
    assert_eq!(sent.unwrap().name, name);
    assert_eq!(posts(&fixture), 2);
    assert_eq!(trace.writes_attempted, [ProviderWrite::NetworkPolicyCreate]);
    assert!(trace.creates_unanswered.is_empty());
}

#[tokio::test]
async fn ensure_static_network_policy_is_idempotent_has_no_owner_refs_and_rejects_drift() {
    let fixture = Fixture::new().await;
    let p = policy("10.254.0.0/16");
    let sha = isolation_profile_sha256(&p).unwrap();
    let expected_name = static_network_policy_name(&sha).unwrap();

    // First ensure creates the NetworkPolicy with empty ownerReferences.
    let first = fixture
        .client
        .ensure_static_network_policy(&p, &mut PoolReconcileTrace::default())
        .await
        .unwrap();
    assert_eq!(first.name, expected_name);
    assert_eq!(first.isolation_profile_sha256, sha);
    let row =
        fixture.state.lock().unwrap().rows[&format!("{NETPOL_PREFIX}/{expected_name}")].clone();
    assert!(row["metadata"].get("ownerReferences").is_none());
    assert_eq!(row["metadata"]["labels"][STATIC_NETPOL_LABEL], &sha[..48]);
    assert_eq!(
        row["metadata"]["annotations"][STATIC_NETPOL_DIGEST_ANNOTATION],
        sha
    );
    assert_eq!(
        row["spec"]["podSelector"]["matchLabels"][STATIC_NETPOL_LABEL],
        &sha[..48]
    );
    assert_eq!(row["spec"]["policyTypes"], json!(["Ingress", "Egress"]));

    // Second ensure is idempotent (reuses existing without POST).
    let before = fixture.state.lock().unwrap().calls.len();
    let second = fixture
        .client
        .ensure_static_network_policy(&p, &mut PoolReconcileTrace::default())
        .await
        .unwrap();
    assert_eq!(second, first);
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));

    // Spec drift fails closed with NativePoolConfigurationDrift.
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(&format!("{NETPOL_PREFIX}/{expected_name}"))
        .unwrap()["spec"]["egress"] = json!([]);
    assert!(matches!(
        fixture
            .client
            .ensure_static_network_policy(&p, &mut PoolReconcileTrace::default())
            .await,
        Err(AdapterError::NativePoolConfigurationDrift)
    ));
}

#[tokio::test]
async fn retired_template_leaves_static_netpol_intact_and_op7_revive_succeeds_with_zero_template_gets(
) {
    let mut fixture = Fixture::new().await;
    let p = policy("10.254.0.0/16");
    let sha = isolation_profile_sha256(&p).unwrap();
    let netpol_name = static_network_policy_name(&sha).unwrap();
    fixture.client.config.template_network_policy = Some(p.clone());
    let spec = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &spec).unwrap();

    // 1. Reconcile v2 pool (creates static NetPol + template_v2 + warm pool).
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: spec.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-stage-1".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

    // Opt out of controller-managed networking and retain the static policy selector.
    let template_row = fixture.row("sandboxtemplates", &status.binding.template_name);
    assert_eq!(template_row["spec"]["networkPolicyManagement"], "Unmanaged");
    assert!(template_row["spec"].get("networkPolicy").is_none());
    assert_eq!(
        template_row["spec"]["podTemplate"]["metadata"]["labels"][STATIC_NETPOL_LABEL],
        &sha[..48]
    );

    // 2. Claim + adopt a v2 Sandbox using claim_and_adopt_once.
    let claim_req = request(status.binding.clone());
    let claim_name = v2_claim_name(
        &fixture.client.config.deployment,
        &claim_req.home.sandbox_id,
        claim_req.runtime_generation,
    );
    let claim_key = "a".repeat(64);
    let fence = V2ClaimFence {
        op_id: "op-claim-1".into(),
        op_fence: 1,
        claim_key: claim_key.clone(),
        claim_name: claim_name.clone(),
    };
    let mut claim_obj = model::claim_v2(&fixture.client.config, &claim_req, &fence).unwrap();
    claim_obj.metadata.uid = Some("v2-claim-uid".into());
    claim_obj.metadata.resource_version = Some("20".into());
    claim_obj.data["status"] = json!({"sandbox": {"name": "warm-member"}});

    let mut blueprint =
        model::sandbox_spec_v2(&serde_json::from_value(template_row.clone()).unwrap());
    blueprint["operatingMode"] = json!("Running");
    let mut volume = blueprint["volumeClaimTemplates"][0].clone();
    volume["apiVersion"] = json!("v1");
    volume["kind"] = json!("PersistentVolumeClaim");
    volume["metadata"]["name"] = json!("home-warm-member");
    volume["metadata"]["namespace"] = json!("cma-test");
    volume["metadata"]["uid"] = json!("pvc-uid");
    volume["metadata"]["resourceVersion"] = json!("51");
    volume["metadata"]["ownerReferences"] = json!([{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true,"blockOwnerDeletion":true}]);
    let member = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "name": "warm-member",
            "namespace": "cma-test",
            "uid": "member-uid",
            "resourceVersion": "50",
            "generation": 1,
            "ownerReferences": [{"apiVersion": super::API_VERSION, "kind": "SandboxClaim", "name": claim_name, "uid": "v2-claim-uid", "controller": true, "blockOwnerDeletion": true}]
        },
        "spec": blueprint,
        "status": {"conditions": [{"type": "Ready", "status": "True", "observedGeneration": 1}]}
    });
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.insert(
            format!("{}/sandboxclaims/{claim_name}", prefix()),
            serde_json::to_value(claim_obj).unwrap(),
        );
        state.rows.insert(MEMBER.into(), member);
        state.rows.insert(VOLUME.into(), volume);
    }
    let request = V2ClaimRequest {
        wait_for_member_ready: true,
        claim: claim_req,
        fence,
        bind_timeout: Duration::from_secs(2),
    };
    let historical_template = model::template(&fixture.client.config, &spec).unwrap();
    let historical_member = model::sandbox_spec(&historical_template, &status.binding);
    let current_member = fixture.row("sandboxes", "warm-member")["spec"].clone();
    fixture.edit("sandboxes", "warm-member", |row| {
        row["spec"] = historical_member;
    });
    fixture.state.lock().unwrap().calls.clear();
    assert!(matches!(
        fixture.client.claim_and_adopt_once(&request).await,
        Err(crate::AdapterError::Rejected(_))
    ));
    {
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| !call.starts_with("PATCH ") && !call.starts_with("DELETE ")));
        assert!(state.list_queries.is_empty());
    }
    fixture.edit("sandboxes", "warm-member", |row| {
        row["spec"] = current_member;
    });

    let detached = fixture.client.claim_and_adopt_once(&request).await.unwrap();
    assert_eq!(
        detached.isolation_profile_sha256.as_deref(),
        Some(sha.as_str())
    );

    // 3. Start PoolReflectorCache, retire pool & template via retire_pool_v2 (0 LISTs!).
    let handle =
        PoolReflectorCache::spawn(fixture.kubernetes.clone(), fixture.client.config.clone());
    assert!(
        handle
            .cache()
            .wait_initial_sync(Duration::from_secs(2))
            .await
    );
    let cache = Arc::new(handle.cache());
    let v2_pools = fixture.client.clone().with_reflector_cache(cache.clone());

    assert_eq!(
        v2_pools
            .retire_pool_v2(
                &config_sha256,
                Some(&status.binding.uid),
                Some(&status.binding.template_uid),
            )
            .await
            .unwrap(),
        PoolRemovalStatus::PendingPoolDeletion
    );
    assert_eq!(
        v2_pools
            .retire_pool_v2(&config_sha256, None, Some(&status.binding.template_uid))
            .await
            .unwrap(),
        PoolRemovalStatus::PendingTemplateDeletion
    );
    assert_eq!(
        v2_pools
            .retire_pool_v2(&config_sha256, None, None)
            .await
            .unwrap(),
        PoolRemovalStatus::Removed
    );
    // Static NetworkPolicy survived untouched!
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .contains_key(&format!("{NETPOL_PREFIX}/{netpol_name}")));

    // 4. Simulate Op 7 Revive after pool & template are 404: 0 Template/Pool GETs!
    fixture.state.lock().unwrap().calls.clear();
    v2_pools
        .verify_explicit_template_policy(&detached.origin.claim.request.pool)
        .await
        .unwrap();
    let revive_req = runtime_tests::request_with_spec(&detached.attachment, 2, &spec);
    let desired_revived = v2_pools
        .runtime_desired(&detached.origin, &revive_req, "warm-member")
        .await
        .unwrap();
    assert_eq!(
        desired_revived.data["spec"]["podTemplate"]["metadata"]["labels"][STATIC_NETPOL_LABEL],
        &sha[..48]
    );
    assert!(
        desired_revived.data["spec"]["podTemplate"]["metadata"]["labels"]
            .get("agents.x-k8s.io/sandbox-template-ref-hash")
            .is_none()
    );
    let calls = fixture.state.lock().unwrap().calls.clone();
    assert!(!calls
        .iter()
        .any(|(c, _)| c.contains("sandboxtemplates") || c.contains("sandboxwarmpools")));
    assert!(!calls.iter().any(|(c, _)| c.contains("networkpolicies")));
    handle.shutdown();
}
