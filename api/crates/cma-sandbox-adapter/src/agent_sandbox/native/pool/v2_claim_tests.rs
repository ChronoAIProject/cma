//! Contract & chaos tests for Warm Pool v2 `claim_and_adopt_once`, `retire_pool_v2`,
//! `reconcile_pool_target_v2` ABA fence defense, physical-quiescence cleanup, and
//! fault injection through `MockNativePoolControlV2`.
use std::time::Duration;

use serde_json::{json, Value};

use super::fixture::{prefix, Fixture};
use super::fixture_watch::WatchScript;
use super::home_tests::{MEMBER, VOLUME};
use super::tests::{request, spec};
use super::{
    model, v2_claim_name, AbortedClaimAbsence, AbortedClaimCheckpoint, MockNativePoolControlV2,
    MockWarmPoolFault, NativePoolControlV2, NativePoolPodPolicy, NativePoolSpec, PoolFenceMetadata,
    PoolReconcileSpec, PoolReconcileTrace, PoolRemovalStatus, PoolWriteDecision, V2ClaimFence,
    V2ClaimRequest,
};
use crate::HomeVolumeMode;
use cma_sandbox_contract::error::AdapterError;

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
fn v2_claim_name_matches_wp0_deterministic_key_tree_golden_vector() {
    // Golden SHA-256 vector from layer2-core::operation_keys_tests::pool_claim_lease_and_name_are_deterministic_and_framed.
    assert_eq!(
        v2_claim_name("staging", "sandbox-a", 3),
        "cma-claim-93f2ec69ec0a81d30ba2e319c30b82f2757efe77ab29c5ea"
    );
    // Framed boundaries prevent concatenation ambiguity across deployment & sandbox_id.
    assert_ne!(v2_claim_name("a:b", "c", 1), v2_claim_name("a", "b:c", 1));
    assert_ne!(v2_claim_name("ab", "c", 1), v2_claim_name("a", "bc", 1));
}

#[tokio::test]
async fn legacy_member_shape_requires_a_historical_claim_receipt() {
    let mut fixture = Fixture::new().await;
    fixture.client.config.template_network_policy =
        Some(super::network_policy_tests::policy("10.254.0.0/16"));
    let s = v2_spec();
    let config = &fixture.client.config;
    let legacy = model::template(config, &s).unwrap();
    let mut v2 = model::template_v2(config, &s).unwrap();
    v2.metadata.uid = Some("template-uid".into());
    let mut pool = model::pool(config, &s, &v2, 1).unwrap();
    pool.metadata.uid = Some("pool-uid".into());
    let binding = super::management::binding(config, &s, &v2, &pool).unwrap();
    let req = request(binding);
    let legacy_spec = model::sandbox_spec(&legacy, &req.pool);
    let current_spec = model::sandbox_spec_v2(&v2);
    let claim_name = super::home_origin::claim_name(
        &config.deployment,
        &req.home.sandbox_id,
        req.runtime_generation,
    )
    .unwrap();
    let mut origin = super::NativePoolHomeOrigin::new(
        super::NativePoolClaim {
            request: req,
            name: claim_name,
            uid: "claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("warm-member".into()),
        },
        "member-uid".into(),
        "pvc-uid".into(),
    );
    let pools = fixture.client.clone().with_static_network_policy_mode(true);
    let member = |spec, origin: &super::NativePoolHomeOrigin| {
        serde_json::from_value(json!({
            "apiVersion": super::API_VERSION,
            "kind": "Sandbox",
            "metadata": {
                "name": "warm-member",
                "uid": "member-uid",
                "annotations": {
                    (super::NATIVE_HOME_ANNOTATION): serde_json::to_string(origin).unwrap(),
                },
            },
            "spec": spec,
        }))
        .unwrap()
    };
    assert!(pools
        .member_spec(&member(legacy_spec.clone(), &origin), &origin, false)
        .unwrap());

    origin.claim.name = v2_claim_name(
        &config.deployment,
        &origin.claim.request.home.sandbox_id,
        origin.claim.request.runtime_generation,
    );
    assert!(matches!(
        pools.member_spec(&member(legacy_spec, &origin), &origin, false),
        Err(AdapterError::AdmittedSandboxSpecDrift)
    ));
    assert!(pools
        .member_spec(&member(current_spec, &origin), &origin, false)
        .unwrap());
    assert!(fixture.state.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn reconcile_v2_rejects_stale_aba_fence_with_zero_patches_and_handles_412_retryably() {
    let fixture = Fixture::new().await;
    let s = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();

    // Create pool at fence 6 with 4 replicas.
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 4,
                fence: PoolFenceMetadata {
                    op_id: "op-6".into(),
                    op_fence: 6,
                    release_seq: 2,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
    assert_eq!(status.desired_replicas, 4);

    // Identical replay at fence 6, replicas 4 emits 0 PATCHes!
    let before_replay = fixture.state.lock().unwrap().calls.len();
    let mut replay_trace = PoolReconcileTrace::default();
    let replayed = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 4,
                fence: PoolFenceMetadata {
                    op_id: "op-6".into(),
                    op_fence: 6,
                    release_seq: 2,
                },
            },
            &mut replay_trace,
        )
        .await
        .unwrap();
    assert_eq!(replayed.desired_replicas, 4);
    assert!(replay_trace.writes_attempted.is_empty());
    assert_eq!(
        replay_trace.pool,
        Some(PoolWriteDecision::Unchanged {
            pool_uid: Some(status.binding.uid.clone())
        })
    );
    assert!(!fixture.state.lock().unwrap().calls[before_replay..]
        .iter()
        .any(|(c, _)| c.starts_with("PATCH ")));

    // Stale ABA packet at fence 5 attempting to overwrite replicas to 2 MUST fail with 0 PATCHes!
    let before_stale = fixture.state.lock().unwrap().calls.len();
    let mut stale_trace = PoolReconcileTrace::default();
    let err = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 2,
                fence: PoolFenceMetadata {
                    op_id: "op-5-stale".into(),
                    op_fence: 5,
                    release_seq: 1,
                },
            },
            &mut stale_trace,
        )
        .await
        .unwrap_err();
    assert_eq!(err, AdapterError::NativePoolTargetSuperseded);
    // The refusal names the fences it compared, and no provider write was attempted.
    assert!(stale_trace.writes_attempted.is_empty());
    assert_eq!(
        stale_trace.pool,
        Some(PoolWriteDecision::RefusedStaleFence {
            pool_uid: Some(status.binding.uid.clone()),
            held_fence: 5,
            observed_fence: 6,
        })
    );
    assert!(!fixture.state.lock().unwrap().calls[before_stale..]
        .iter()
        .any(|(c, _)| c.starts_with("PATCH ")));

    // Newer fence 7 with identical replicas 4 emits 0 redundant PATCHes (8.3-1 stale cache race).
    let before_noop = fixture.state.lock().unwrap().calls.len();
    let mut noop_trace = PoolReconcileTrace::default();
    let unchanged = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 4,
                fence: PoolFenceMetadata {
                    op_id: "op-7-noop".into(),
                    op_fence: 7,
                    release_seq: 3,
                },
            },
            &mut noop_trace,
        )
        .await
        .unwrap();
    assert_eq!(unchanged.desired_replicas, 4);
    assert!(noop_trace.writes_attempted.is_empty());
    assert_eq!(
        noop_trace.pool,
        Some(PoolWriteDecision::Unchanged {
            pool_uid: Some(status.binding.uid.clone())
        })
    );
    assert!(!fixture.state.lock().unwrap().calls[before_noop..]
        .iter()
        .any(|(c, _)| c.starts_with("PATCH ")));

    // Conflict (409) on valid fence 7 maps cleanly to retryable Unavailable.
    fixture.state.lock().unwrap().conflict.push(format!(
        "PATCH {}/sandboxwarmpools/{}",
        prefix(),
        status.binding.name
    ));
    let conflict_err = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256,
                spec: s,
                pod_policy,
                target_replicas: 3,
                fence: PoolFenceMetadata {
                    op_id: "op-7".into(),
                    op_fence: 7,
                    release_seq: 3,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(conflict_err, AdapterError::Unavailable(_)));
}

#[tokio::test]
async fn claim_and_adopt_once_obeys_http_budget_rejects_contract3_and_replays_idempotently() {
    check_claim_and_adopt_once(false, false).await;
}

#[tokio::test]
async fn claim_and_adopt_once_revalidates_and_retries_status_conflicts() {
    check_claim_and_adopt_once(true, false).await;
}

#[tokio::test]
async fn claim_and_adopt_once_replays_either_partial_home_annotation() {
    check_claim_and_adopt_once(false, true).await;
}

#[tokio::test]
async fn claim_and_adopt_once_rejects_sandbox_controlled_by_foreign_claim_uid() {
    let fixture = Fixture::new().await;
    let (req, mut claim) = ownership_test_claim(&fixture);
    let original_claim_uid = claim["metadata"]["uid"].as_str().unwrap().to_owned();
    claim["status"] = json!({"sandbox": {"name": "warm-member"}});
    let claim_collection = format!("{}/sandboxclaims", prefix());
    {
        let mut state = fixture.state.lock().unwrap();
        state
            .write_replies
            .push_back((format!("POST {claim_collection}"), 201, claim));
        state.rows.insert(
            MEMBER.into(),
            json!({
                "apiVersion": super::API_VERSION,
                "kind": "Sandbox",
                "metadata": {
                    "name": "warm-member",
                    "namespace": "cma-test",
                    "uid": "member-uid",
                    "resourceVersion": "50",
                    "ownerReferences": [
                        {
                            "apiVersion": super::API_VERSION,
                            "kind": "SandboxClaim",
                            "name": req.fence.claim_name,
                            "uid": original_claim_uid,
                            "controller": true
                        },
                        {
                            "apiVersion": super::API_VERSION,
                            "kind": "SandboxClaim",
                            "name": req.fence.claim_name,
                            "uid": "foreign-claim-uid",
                            "controller": true
                        }
                    ]
                }
            }),
        );
    }

    assert_eq!(
        fixture.client.claim_and_adopt_once(&req).await.unwrap_err(),
        AdapterError::OperationIdentityConflict(
            "native v2 Sandbox is controlled by a different Claim UID".into()
        )
    );
    let state = fixture.state.lock().unwrap();
    assert!(state
        .calls
        .iter()
        .any(|(call, _)| call == &format!("GET {MEMBER}")));
    assert!(state
        .calls
        .iter()
        .all(|(call, _)| !call.starts_with("PATCH ")));
}

#[tokio::test]
async fn claim_and_adopt_once_rejects_claim_uid_replaced_during_binding() {
    let claim_collection = format!("{}/sandboxclaims", prefix());
    for observed_on_watch in [true, false] {
        let fixture = Fixture::new().await;
        let (req, initial) = ownership_test_claim(&fixture);
        let claim_path = format!("{claim_collection}/{}", req.fence.claim_name);
        let mut replacement = initial.clone();
        replacement["metadata"]["uid"] = json!("replacement-claim-uid");
        replacement["metadata"]["resourceVersion"] = json!("12");
        replacement["status"] = json!({"sandbox": {"name": "warm-member"}});
        {
            let mut state = fixture.state.lock().unwrap();
            state.write_replies.push_back((
                format!("POST {claim_collection}"),
                201,
                initial.clone(),
            ));
            let event = if observed_on_watch {
                json!({"type": "ADDED", "object": replacement})
            } else {
                state
                    .read_replies
                    .push_back((claim_path.clone(), 200, replacement));
                json!({"type": "DELETED", "object": initial})
            };
            state
                .watch
                .push_script(&claim_collection, WatchScript::Events(vec![event]));
        }

        assert_eq!(
            fixture.client.claim_and_adopt_once(&req).await.unwrap_err(),
            AdapterError::OperationIdentityConflict(
                "native v2 Claim UID changed while waiting for binding".into()
            ),
            "observed on watch: {observed_on_watch}"
        );
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .any(|(call, _)| call == &format!("WATCH {claim_collection}")));
        assert_eq!(
            state
                .calls
                .iter()
                .any(|(call, _)| call == &format!("GET {claim_path}")),
            !observed_on_watch
        );
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| { call != &format!("GET {MEMBER}") && !call.starts_with("PATCH ") }));
    }
}

fn ownership_test_claim(fixture: &Fixture) -> (V2ClaimRequest, Value) {
    let config = &fixture.client.config;
    let spec = v2_spec();
    let mut template = model::template_v2(config, &spec).unwrap();
    template.metadata.uid = Some("template-uid".into());
    let mut pool = model::pool(config, &spec, &template, 1).unwrap();
    pool.metadata.uid = Some("pool-uid".into());
    let claim = request(super::management::binding(config, &spec, &template, &pool).unwrap());
    let claim_name = v2_claim_name(
        &config.deployment,
        &claim.home.sandbox_id,
        claim.runtime_generation,
    );
    let req = V2ClaimRequest {
        wait_for_member_ready: true,
        claim,
        fence: V2ClaimFence {
            op_id: "op-claim".into(),
            op_fence: 1,
            claim_key: "b".repeat(64),
            claim_name,
        },
        bind_timeout: Duration::from_secs(3),
    };
    let mut initial = model::claim_v2(config, &req.claim, &req.fence).unwrap();
    initial.metadata.uid = Some("initial-claim-uid".into());
    initial.metadata.resource_version = Some("11".into());
    (req, serde_json::to_value(initial).unwrap())
}

async fn check_claim_and_adopt_once(conflicting_status: bool, partial_annotation: bool) {
    let fixture = Fixture::new().await;
    let s = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-1".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

    // Fresh claim with runtime-contract="3" MUST be rejected before any K8s HTTP call.
    let mut bad_binding = status.binding.clone();
    bad_binding
        .spec
        .image
        .labels
        .insert(cma_runtime_wire::capabilities::RUNTIME_CONTRACT_LABEL.into(), "3".into());
    let bad_req = request(bad_binding);
    let claim_name = v2_claim_name(
        &fixture.client.config.deployment,
        &bad_req.home.sandbox_id,
        bad_req.runtime_generation,
    );
    let claim_key = "b".repeat(64);
    let before_bad = fixture.state.lock().unwrap().calls.len();
    assert!(matches!(
        fixture
            .client
            .claim_and_adopt_once(&V2ClaimRequest {
                wait_for_member_ready: true,
                claim: bad_req,
                fence: V2ClaimFence {
                    op_id: "op-bad".into(),
                    op_fence: 1,
                    claim_key: claim_key.clone(),
                    claim_name: claim_name.clone(),
                },
                bind_timeout: Duration::from_secs(1),
            })
            .await,
        Err(AdapterError::RuntimeContractMismatch(_))
    ));
    assert_eq!(fixture.state.lock().unwrap().calls.len(), before_bad);

    // Prepare Sandbox + PVC and spawn background upstream ClaimController binding after claim POST.
    let claim_req = request(status.binding.clone());
    let template_row = fixture.row("sandboxtemplates", &status.binding.template_name);
    let mut blueprint = model::sandbox_spec_v2(&serde_json::from_value(template_row).unwrap());
    blueprint["operatingMode"] = json!("Running");
    let mut volume = blueprint["volumeClaimTemplates"][0].clone();
    volume["apiVersion"] = json!("v1");
    volume["kind"] = json!("PersistentVolumeClaim");
    volume["metadata"]["name"] = json!("home-warm-member");
    volume["metadata"]["namespace"] = json!("cma-test");
    volume["metadata"]["uid"] = json!("pvc-uid");
    volume["metadata"]["resourceVersion"] = json!("51");
    volume["metadata"]["ownerReferences"] = json!([{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true,"blockOwnerDeletion":true}]);

    let claim_path = format!("{}/sandboxclaims/{claim_name}", prefix());
    let state_bg = fixture.state.clone();
    let claim_name_bg = claim_name.clone();
    let claim_path_bg = claim_path.clone();
    let binder = tokio::spawn(async move {
        loop {
            let ready = {
                let mut locked = state_bg.lock().unwrap();
                if let Some(claim_uid) = locked
                    .rows
                    .get(&claim_path_bg)
                    .and_then(|r| r["metadata"]["uid"].as_str())
                    .map(str::to_owned)
                {
                    let member = json!({
                        "apiVersion": "agents.x-k8s.io/v1beta1",
                        "kind": "Sandbox",
                        "metadata": {
                            "name": "warm-member",
                            "namespace": "cma-test",
                            "uid": "member-uid",
                            "resourceVersion": "50",
                            "generation": 1,
                            "ownerReferences": [{"apiVersion": super::API_VERSION, "kind": "SandboxClaim", "name": claim_name_bg, "uid": claim_uid, "controller": true, "blockOwnerDeletion": true}]
                        },
                        "spec": blueprint,
                        "status": {"conditions": [{"type": "Ready", "status": "True", "observedGeneration": 1}]}
                    });
                    locked.rows.insert(MEMBER.into(), member);
                    locked.rows.insert(VOLUME.into(), volume.clone());
                    locked.rows.get_mut(&claim_path_bg).unwrap()["status"] =
                        json!({"sandbox": {"name": "warm-member"}});
                    locked.watch.notify.notify_waiters();
                    true
                } else {
                    false
                }
            };
            if ready {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });

    fixture.state.lock().unwrap().calls.clear();
    let req = V2ClaimRequest {
        wait_for_member_ready: true,
        claim: claim_req,
        fence: V2ClaimFence {
            op_id: "op-claim-2".into(),
            op_fence: 2,
            claim_key: claim_key.clone(),
            claim_name: claim_name.clone(),
        },
        bind_timeout: Duration::from_secs(3),
    };
    #[cfg(feature = "qualification-hooks")]
    {
        let _ = cma_sandbox_contract::warm_pool_qualification::install_claim_created_hook(std::sync::Arc::new(
            ClaimRecorder,
        ));
    }
    if conflicting_status {
        let mut state = fixture.state.lock().unwrap();
        state
            .conflict
            .extend([format!("PATCH {claim_path}"), format!("PATCH {MEMBER}")]);
        state.concurrent_patch_status.insert(
            claim_path.clone(),
            json!({"sandbox": {"name": "warm-member"}, "phase": "Bound"}),
        );
        state.concurrent_patch_status.insert(
            MEMBER.into(),
            json!({"conditions": [{"type": "Ready", "status": "True", "observedGeneration": 1}],
                   "replicas": 1}),
        );
    }
    let authority = fixture.client.claim_and_adopt_once(&req).await.unwrap();
    // FP2 observed the verified Claim before adoption, with its fence, and
    // named the same Claim UID the adoption then returned.
    #[cfg(feature = "qualification-hooks")]
    {
        let created = CLAIMS_CREATED.lock().unwrap();
        let expected = RecordedClaim {
            claim_key: claim_key.clone(),
            claim_name: claim_name.clone(),
            claim_uid: authority.origin.claim.uid.clone(),
            sandbox_id: req.claim.home.sandbox_id.clone(),
            pool_id: req.claim.pool.config_sha256.clone(),
            op_id: "op-claim-2".to_owned(),
            op_fence: 2,
        };
        assert!(!expected.claim_uid.is_empty());
        assert!(created.contains(&expected), "{created:?}");
    }
    binder.await.unwrap();
    assert!(authority.sandbox_ready);
    assert_eq!(authority.origin.claim.name, claim_name);
    assert_eq!(
        authority.origin.claim.sandbox_name.as_deref(),
        Some("warm-member")
    );
    {
        let state = fixture.state.lock().unwrap();
        let member_row = &state.rows[MEMBER];
        assert_eq!(
            member_row["metadata"]["labels"][super::OWNER_LABEL],
            fixture.client.config.deployment
        );
        assert_eq!(
            member_row["metadata"]["annotations"]["cma/sandbox"],
            req.claim.home.sandbox_id
        );
        assert_eq!(
            member_row["metadata"]["annotations"]["cma/runtime-generation"],
            req.claim.runtime_generation.to_string()
        );
    }

    // Assert strict single-pass HTTP budget: <= 6 HTTP calls, 0 LISTs, 0 Template/Pool GETs!
    let calls = fixture.state.lock().unwrap().calls.clone();
    let post_path = format!("POST {}/sandboxclaims", prefix());
    let (_, posted) = calls.iter().find(|(call, _)| call == &post_path).unwrap();
    assert_eq!(posted["metadata"]["name"], req.fence.claim_name);
    assert_eq!(posted["metadata"]["namespace"], fixture.client.config.namespace);
    assert_eq!(posted["metadata"]["labels"][super::OWNER_LABEL], fixture.client.config.deployment);
    assert_eq!(posted["metadata"]["annotations"], json!({
        "cma/native-pool-config":cma_runtime_wire::provider_finality::provider_request_digest(&req.claim).unwrap(),
        "cma/pool-claim-request":serde_json::to_string(&req.claim).unwrap(),
        "cma/op-id":"op-claim-2","cma/op-fence":"2","cma/pool-claim-key":claim_key,
    }));
    assert_eq!(posted["spec"], json!({"warmPoolRef":{"name":req.claim.pool.name}}));
    if conflicting_status {
        for path in [claim_path.as_str(), MEMBER] {
            let method = format!("PATCH {path}");
            let patches: Vec<_> = calls.iter().filter(|(call, _)| call == &method).collect();
            assert_eq!(patches.len(), 2, "{calls:?}");
            assert_eq!(
                patches[0].1["metadata"]["uid"],
                patches[1].1["metadata"]["uid"]
            );
            assert_ne!(
                patches[0].1["metadata"]["resourceVersion"],
                patches[1].1["metadata"]["resourceVersion"]
            );
            let read = format!("GET {path}");
            let effects: Vec<_> = calls
                .iter()
                .map(|(call, _)| call)
                .filter(|call| *call == &method || *call == &read)
                .collect();
            assert_eq!(effects[effects.len() - 3..], [&method, &read, &method]);
        }
        assert_eq!(
            fixture.state.lock().unwrap().rows[&claim_path]["status"]["phase"],
            "Bound"
        );
        assert_eq!(
            fixture.state.lock().unwrap().rows[MEMBER]["status"]["replicas"],
            1
        );
        assert!(calls.len() <= 10, "expected <= 10 calls, got {calls:?}");
    } else {
        assert!(calls.len() <= 6, "expected <= 6 calls, got {calls:?}");
    }
    assert!(!calls
        .iter()
        .any(|(c, _)| c.contains("sandboxtemplates") || c.contains("sandboxwarmpools")));
    assert!(!calls
        .iter()
        .any(|(c, _)| c == &format!("GET {}/sandboxclaims", prefix())));

    // Idempotent 409 replay after takeover reuses exact claim with 0 PATCHes!
    fixture.state.lock().unwrap().calls.clear();
    let replayed = fixture.client.claim_and_adopt_once(&req).await.unwrap();
    assert_eq!(replayed.origin, authority.origin);
    assert!(!fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(c, _)| c.starts_with("PATCH ")));

    if partial_annotation {
        use super::NATIVE_HOME_ANNOTATION;

        // Recreate both partial states with the original durable annotation
        // on the other object and a newer Claim status resourceVersion.
        let claim_path = claim_path.as_str();
        let original = serde_json::to_string(&authority.origin).unwrap();
        for missing in [claim_path, MEMBER] {
            {
                let mut state = fixture.state.lock().unwrap();
                state.calls.clear();
                state.rows.get_mut(missing).unwrap()["metadata"]["annotations"]
                    .as_object_mut()
                    .unwrap()
                    .remove(NATIVE_HOME_ANNOTATION)
                    .unwrap();
                let claim = state.rows.get_mut(claim_path).unwrap();
                claim["metadata"]["resourceVersion"] = json!("902");
                claim["status"]["phase"] = json!("Bound");
            }

            let recovered = fixture.client.claim_and_adopt_once(&req).await.unwrap();
            assert_eq!(recovered.origin, authority.origin);
            assert_eq!(recovered.attachment, authority.attachment);
            let state = fixture.state.lock().unwrap();
            for path in [claim_path, MEMBER] {
                assert_eq!(
                    state.rows[path]["metadata"]["annotations"][NATIVE_HOME_ANNOTATION],
                    original
                );
                assert!(state
                    .calls
                    .iter()
                    .any(|(call, _)| call == &format!("GET {path}")));
            }
            let patches: Vec<_> = state
                .calls
                .iter()
                .map(|(call, _)| call.as_str())
                .filter(|call| call.starts_with("PATCH "))
                .collect();
            assert_eq!(patches, [format!("PATCH {missing}")]);
        }

        // A different UID in the surviving annotation is an ownership refusal.
        {
            let mut state = fixture.state.lock().unwrap();
            state.calls.clear();
            let mut foreign = authority.origin.clone();
            foreign.sandbox_uid = "another-sandbox-uid".into();
            state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]
                [NATIVE_HOME_ANNOTATION] = json!(serde_json::to_string(&foreign).unwrap());
        }
        assert!(matches!(
            fixture.client.claim_and_adopt_once(&req).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        {
            let mut state = fixture.state.lock().unwrap();
            assert!(!state
                .calls
                .iter()
                .any(|(call, _)| call.starts_with("PATCH ")));
            state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]
                [NATIVE_HOME_ANNOTATION] = json!(original);
        }
    }

    // Foreign claim_key MUST be refused on replay and on aborted cleanup!
    let wrong_key = "c".repeat(64);
    let empty_cp = AbortedClaimCheckpoint::default();
    assert!(fixture
        .client
        .delete_aborted_claim_and_confirm_absent(&claim_name, &wrong_key, &empty_cp)
        .await
        .is_err());

    // Checkpoint-before-DELETE: first call discovers Claim UID, Sandbox name/UID, and PVC UID
    // WITHOUT deleting any K8s resource yet!
    let checkpoint = match fixture
        .client
        .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &empty_cp)
        .await
        .unwrap()
    {
        AbortedClaimAbsence::NeedsCheckpoint(cp) => cp,
        other => panic!("expected NeedsCheckpoint before DELETE, got {other:?}"),
    };
    assert_eq!(
        checkpoint.claim_uid.as_deref(),
        Some(authority.origin.claim.uid.as_str())
    );
    assert_eq!(checkpoint.sandbox_name.as_deref(), Some("warm-member"));
    assert_eq!(checkpoint.sandbox_uid.as_deref(), Some("member-uid"));
    assert_eq!(checkpoint.pvc_uid.as_deref(), Some("pvc-uid"));
    assert!(fixture.state.lock().unwrap().rows.contains_key(&claim_path));

    // Mismatched Claim UID MUST be refused!
    let mut bad_uid = checkpoint.clone();
    bad_uid.claim_uid = Some("wrong-claim-uid".into());
    assert!(fixture
        .client
        .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &bad_uid)
        .await
        .is_err());

    // Physical quiescence cleanup: Foreground DELETE -> StillTerminating -> 404 -> ConfirmedAbsent!
    fixture
        .state
        .lock()
        .unwrap()
        .precondition_failed
        .push(format!("DELETE {claim_path}"));
    assert!(matches!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &checkpoint)
            .await,
        Err(AdapterError::Unavailable(_))
    ));
    // Next call issues Foreground DELETE (Claim removed by fixture -> StillTerminating first!).
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &checkpoint)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    // Sandbox member still exists -> DELETE issued -> StillTerminating!
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &checkpoint)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    // If the owned PVC still exists after the claim and Sandbox return 404, cleanup is still pending.
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &checkpoint)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    // Remove PVC (simulating GC completion) -> ConfirmedAbsent with 0 LISTs!
    fixture.state.lock().unwrap().rows.remove(VOLUME);
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &checkpoint)
            .await
            .unwrap(),
        AbortedClaimAbsence::ConfirmedAbsent {
            observed_claim_uid: checkpoint.claim_uid.clone(),
        }
    );
    assert!(fixture.state.lock().unwrap().list_queries.is_empty());
}

#[tokio::test]
async fn cleanup_checkpoints_cold_member_before_assignment_and_deletes_unowned_pvc_by_uid() {
    let fixture = Fixture::new().await;
    fixture.reject_forbidden_lists();
    let ns = fixture.client.config.namespace.clone();
    let deployment = fixture.client.config.deployment.clone();
    let claim_name = "cma-claim-0123456789abcdef0123456789abcdef0123456789abcdef";
    let claim_key = "e".repeat(64);
    let claim_path = format!("{}/sandboxclaims/{claim_name}", prefix());
    let cold_member_path =
        format!("/apis/agents.x-k8s.io/v1beta1/namespaces/{ns}/sandboxes/{claim_name}");
    let cold_pvc_path = format!("/api/v1/namespaces/{ns}/persistentvolumeclaims/home-{claim_name}");
    {
        let mut state = fixture.state.lock().unwrap();
        // SandboxClaim has NO status.sandbox.name published yet, while its cold member
        // (named after claim_name) is already owned by claim-uid-99!
        state.rows.insert(
            claim_path.clone(),
            json!({
                "apiVersion": super::API_VERSION,
                "kind": "SandboxClaim",
                "metadata": {
                    "name": claim_name,
                    "namespace": ns,
                    "uid": "claim-uid-99",
                    "resourceVersion": "10",
                    "labels": { super::OWNER_LABEL: deployment },
                    "annotations": { model::CLAIM_KEY_ANNOTATION: claim_key },
                },
                "spec": { "sandboxTemplateRef": { "name": "cma-template-test" } },
            }),
        );
        state.rows.insert(
            cold_member_path.clone(),
            json!({
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "metadata": {
                    "name": claim_name,
                    "namespace": ns,
                    "uid": "member-uid-99",
                    "resourceVersion": "11",
                    "ownerReferences": [{
                        "apiVersion": super::API_VERSION,
                        "kind": "SandboxClaim",
                        "name": claim_name,
                        "uid": "claim-uid-99",
                    }],
                },
            }),
        );
        state.rows.insert(
            cold_pvc_path.clone(),
            json!({
                "apiVersion": "v1",
                "kind": "PersistentVolumeClaim",
                "metadata": {
                    "name": format!("home-{claim_name}"),
                    "namespace": ns,
                    "uid": "pvc-uid-99",
                    "resourceVersion": "12",
                    "ownerReferences": [{
                        "apiVersion": "agents.x-k8s.io/v1beta1",
                        "kind": "Sandbox",
                        "name": claim_name,
                        "uid": "member-uid-99",
                    }],
                },
            }),
        );
    }
    let cp = match fixture
        .client
        .delete_aborted_claim_and_confirm_absent(
            claim_name,
            &claim_key,
            &AbortedClaimCheckpoint::default(),
        )
        .await
        .unwrap()
    {
        AbortedClaimAbsence::NeedsCheckpoint(cp) => cp,
        other => {
            panic!("expected NeedsCheckpoint discovering cold member before DELETE, got {other:?}")
        }
    };
    assert_eq!(cp.claim_uid.as_deref(), Some("claim-uid-99"));
    assert_eq!(cp.sandbox_name.as_deref(), Some(claim_name));
    assert_eq!(cp.sandbox_uid.as_deref(), Some("member-uid-99"));
    assert_eq!(cp.pvc_uid.as_deref(), Some("pvc-uid-99"));
    assert!(
        !fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(call, _)| call
                == &format!("GET /apis/agents.x-k8s.io/v1beta1/namespaces/{ns}/sandboxes")),
        "aborted claim cleanup must issue ZERO Sandbox LIST calls"
    );

    // Simulate Claim + Member gone, AND ownerReferences stripped from the original PVC!
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&claim_path);
        state.rows.remove(&cold_member_path);
        state.rows.get_mut(&cold_pvc_path).unwrap()["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("ownerReferences");
    }
    // Must STILL detect & delete the original PVC by checkpointed UID (never return ConfirmedAbsent while PVC survives!).
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(claim_name, &claim_key, &cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    assert!(!fixture
        .state
        .lock()
        .unwrap()
        .rows
        .contains_key(&cold_pvc_path));
    // Once the PVC is actually absent, confirm absent with the exact Claim UID!
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(claim_name, &claim_key, &cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::ConfirmedAbsent {
            observed_claim_uid: Some("claim-uid-99".into()),
        }
    );
}

#[tokio::test]
async fn cleanup_unbindable_claim_without_sandbox_name_deletes_claim_without_deadlock_or_list() {
    let fixture = Fixture::new().await;
    fixture.reject_forbidden_lists();
    let ns = fixture.client.config.namespace.clone();
    let deployment = fixture.client.config.deployment.clone();
    let claim_name = "cma-claim-111111111111111111111111111111111111111111111111";
    let claim_key = "f".repeat(64);
    let claim_path = format!("{}/sandboxclaims/{claim_name}", prefix());
    fixture.state.lock().unwrap().rows.insert(
        claim_path.clone(),
        json!({
            "apiVersion": super::API_VERSION,
            "kind": "SandboxClaim",
            "metadata": {
                "name": claim_name,
                "namespace": ns,
                "uid": "claim-uid-unbindable",
                "resourceVersion": "20",
                "labels": { super::OWNER_LABEL: deployment },
                "annotations": { model::CLAIM_KEY_ANNOTATION: claim_key },
            },
            "spec": { "sandboxTemplateRef": { "name": "cma-template-test" } },
        }),
    );
    // Pass 1: Checkpoint claim_uid before issuing Foreground DELETE.
    let cp = match fixture
        .client
        .delete_aborted_claim_and_confirm_absent(
            claim_name,
            &claim_key,
            &AbortedClaimCheckpoint::default(),
        )
        .await
        .unwrap()
    {
        AbortedClaimAbsence::NeedsCheckpoint(cp) => cp,
        other => panic!("expected NeedsCheckpoint for unbindable Claim, got {other:?}"),
    };
    assert_eq!(cp.claim_uid.as_deref(), Some("claim-uid-unbindable"));
    assert!(cp.sandbox_name.is_none());
    assert!(fixture.state.lock().unwrap().rows.contains_key(&claim_path));

    // Pass 2: Issues Foreground DELETE with Preconditions even though status.sandbox.name is absent.
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(claim_name, &claim_key, &cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    assert!(!fixture.state.lock().unwrap().rows.contains_key(&claim_path));

    // Pass 3: Confirms absent cleanly without deadlocking or issuing any LIST.
    assert_eq!(
        fixture
            .client
            .delete_aborted_claim_and_confirm_absent(claim_name, &claim_key, &cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::ConfirmedAbsent {
            observed_claim_uid: Some("claim-uid-unbindable".into()),
        }
    );
    let calls = fixture.state.lock().unwrap().calls.clone();
    assert!(calls
        .iter()
        .any(|(call, _)| call == &format!("DELETE {claim_path}")));
    assert!(calls.iter().all(|(call, _)| {
        call != &format!("GET /apis/agents.x-k8s.io/v1beta1/namespaces/{ns}/sandboxes")
            && call != &format!("GET {}/sandboxclaims", prefix())
            && call != &format!("GET /api/v1/namespaces/{ns}/pods")
            && call != &format!("GET /api/v1/namespaces/{ns}/persistentvolumeclaims")
    }));
}

#[tokio::test]
async fn claim_and_adopt_once_waits_for_cold_fallback_member_ready_and_admits_runtime() {
    let fixture = Fixture::new().await;
    fixture.reject_forbidden_lists();
    let s = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256,
                spec: s.clone(),
                pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-cold-1".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

    let mut claim_req = request(status.binding.clone());
    let claim_name = v2_claim_name(
        &fixture.client.config.deployment,
        &claim_req.home.sandbox_id,
        claim_req.runtime_generation,
    );
    let claim_key = "a".repeat(64);
    let client = super::runtime_tests::client(&fixture, false);
    claim_req.home.scope = Some(
        crate::HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &[
                "fixture",
                &fixture.client.config.namespace,
                &fixture.client.config.deployment,
            ],
        )
        .unwrap(),
    );
    let template_row = fixture.row("sandboxtemplates", &status.binding.template_name);
    let mut blueprint = model::sandbox_spec_v2(&serde_json::from_value(template_row).unwrap());
    blueprint["operatingMode"] = json!("Running");
    let mut volume = blueprint["volumeClaimTemplates"][0].clone();
    volume["apiVersion"] = json!("v1");
    volume["kind"] = json!("PersistentVolumeClaim");
    volume["metadata"]["name"] = json!("home-warm-member");
    volume["metadata"]["namespace"] = json!("cma-test");
    volume["metadata"]["uid"] = json!("pvc-uid");
    volume["metadata"]["resourceVersion"] = json!("51");
    volume["metadata"]["ownerReferences"] = json!([{
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "name": "warm-member",
        "uid": "member-uid",
        "controller": true,
        "blockOwnerDeletion": true
    }]);

    let claim_path = format!("{}/sandboxclaims/{claim_name}", prefix());
    let members_path = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
    let patch_entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let patch_release = std::sync::Arc::new(tokio::sync::Notify::new());
    fixture
        .state
        .lock()
        .unwrap()
        .response_gates
        .push_back(super::fixture::ResponseGate {
            call: format!("PATCH {MEMBER}"),
            after_call: None,
            entered: patch_entered.clone(),
            release: patch_release.clone(),
            disconnect: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
    let state_bg = fixture.state.clone();
    let claim_name_bg = claim_name.clone();
    let claim_path_bg = claim_path.clone();
    let binder = tokio::spawn(async move {
        // Phase 1: bind Claim to a cold-fallback Sandbox whose Ready condition is not yet True.
        loop {
            let bound = {
                let mut locked = state_bg.lock().unwrap();
                if let Some(claim_uid) = locked
                    .rows
                    .get(&claim_path_bg)
                    .and_then(|r| r["metadata"]["uid"].as_str())
                    .map(str::to_owned)
                {
                    let member = json!({
                        "apiVersion": "agents.x-k8s.io/v1beta1",
                        "kind": "Sandbox",
                        "metadata": {
                            "name": "warm-member",
                            "namespace": "cma-test",
                            "uid": "member-uid",
                            "resourceVersion": "50",
                            "generation": 1,
                            "ownerReferences": [{
                                "apiVersion": super::API_VERSION,
                                "kind": "SandboxClaim",
                                "name": claim_name_bg,
                                "uid": claim_uid,
                                "controller": true,
                                "blockOwnerDeletion": true
                            }]
                        },
                        "spec": blueprint,
                        "status": {"conditions": [{"type": "Ready", "status": "False", "observedGeneration": 1}]}
                    });
                    locked.rows.insert(MEMBER.into(), member);
                    locked.rows.insert(VOLUME.into(), volume.clone());
                    locked.rows.get_mut(&claim_path_bg).unwrap()["status"] =
                        json!({"sandbox": {"name": "warm-member"}});
                    locked.watch.notify.notify_waiters();
                    true
                } else {
                    false
                }
            };
            if bound {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Phase 2: once PATCH MEMBER has stamped annotations/labels in rows (before returning
        // its Ready=False reply), queue the Ready=True MODIFIED watch event and release PATCH.
        patch_entered.notified().await;
        {
            let mut locked = state_bg.lock().unwrap();
            let row = locked.rows.get_mut(MEMBER).unwrap();
            assert!(row["metadata"]["annotations"][super::NATIVE_HOME_ANNOTATION].is_string());
            row["metadata"]["resourceVersion"] = json!("60");
            row["status"] = json!({
                "conditions": [{"type": "Ready", "status": "True", "observedGeneration": 1}]
            });
            let ready_obj = row.clone();
            locked.watch.push_script(
                members_path,
                WatchScript::Events(vec![json!({"type": "MODIFIED", "object": ready_obj})]),
            );
        }
        patch_release.notify_one();
    });

    let req = V2ClaimRequest {
        wait_for_member_ready: true,
        claim: claim_req,
        fence: V2ClaimFence {
            op_id: "op-cold-claim".into(),
            op_fence: 1,
            claim_key,
            claim_name,
        },
        bind_timeout: Duration::from_secs(3),
    };
    let authority = fixture.client.claim_and_adopt_once(&req).await.unwrap();
    binder.await.unwrap();
    assert!(authority.sandbox_ready);
    assert_eq!(authority.member_resource_version, "60");
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(call, _)| call == &format!("WATCH {members_path}")));

    // Pre-stamped cma/sandbox, cma/runtime-generation, and OWNER_LABEL must allow
    // subsequent admit_pool_runtime (post-txn2) without false conflict rejection.
    let runtime_req = super::runtime_tests::request_with_spec(&authority.attachment, 1, &s);
    let handle = client
        .admit_pool_runtime(&authority.origin.claim, &authority.attachment, &runtime_req)
        .await
        .unwrap();
    assert_eq!(handle.as_str(), "agent-sandbox:warm-member:member-uid");
}

#[tokio::test]
async fn foreground_adopts_an_unready_member_while_refill_waits_for_readiness() {
    const CREATED: &str = "2026-11-17T00:00:00Z";
    const MEMBERS: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";

    let fixture = Fixture::new().await;
    let (mut req, mut claim) = ownership_test_claim(&fixture);
    let name = req.fence.claim_name.clone();
    claim["metadata"]["creationTimestamp"] = json!(CREATED);
    claim["status"] = json!({"sandbox": {"name": name}});

    let template = model::template_v2(&fixture.client.config, &req.claim.pool.spec).unwrap();
    let mut spec = model::sandbox_spec_v2(&template);
    spec["operatingMode"] = json!("Running");
    let mut pvc = spec["volumeClaimTemplates"][0].clone();
    pvc["apiVersion"] = json!("v1");
    pvc["kind"] = json!("PersistentVolumeClaim");
    pvc["metadata"]["name"] = json!(format!("home-{name}"));
    pvc["metadata"]["namespace"] = json!("cma-test");
    pvc["metadata"]["uid"] = json!("pvc-uid");
    pvc["metadata"]["resourceVersion"] = json!("51");
    pvc["metadata"]["ownerReferences"] = json!([{
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox", "name": name,
        "uid": "member-uid", "controller": true, "blockOwnerDeletion": true
    }]);
    let member = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {
            "name": name, "namespace": "cma-test", "uid": "member-uid",
            "resourceVersion": "50", "generation": 1, "creationTimestamp": CREATED,
            "ownerReferences": [{
                "apiVersion": super::API_VERSION, "kind": "SandboxClaim", "name": name,
                "uid": claim["metadata"]["uid"], "controller": true, "blockOwnerDeletion": true
            }]
        },
        "spec": spec,
        "status": {"conditions": [{"type": "Ready", "status": "False", "observedGeneration": 1}]}
    });
    let pod = json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {
            "name": name, "namespace": "cma-test", "uid": "pod-uid", "creationTimestamp": CREATED,
            "labels": {
                "cma/control-plane": "cma-test",
                "agents.x-k8s.io/sandbox-name-hash": super::super::pods::name_hash(&name)
            },
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                "name": name, "uid": "member-uid", "controller": true
            }]
        },
        "status": {"containerStatuses": [{
            "name": "runtime", "image": "runtime", "imageID": "image", "ready": false, "restartCount": 2,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}},
            "lastState": {"terminated": {
                "containerID": "containerd://last", "exitCode": 2, "finishedAt": "2026-11-17T00:00:02Z"
            }}
        }]}
    });
    {
        let mut state = fixture.state.lock().unwrap();
        state
            .rows
            .insert(format!("{}/sandboxclaims/{name}", prefix()), claim);
        state.rows.insert(format!("{MEMBERS}/{name}"), member);
        state
            .rows
            .insert(format!("/api/v1/namespaces/cma-test/pods/{name}"), pod);
        state.rows.insert(
            format!("/api/v1/namespaces/cma-test/persistentvolumeclaims/home-{name}"),
            pvc,
        );
    }

    req.wait_for_member_ready = false;
    let authority = fixture.client.claim_and_adopt_once(&req).await.unwrap();
    assert!(!authority.sandbox_ready);
    let runtime =
        super::runtime_tests::request_with_spec(&authority.attachment, 1, &req.claim.pool.spec);
    let error = super::runtime_tests::client(&fixture, false)
        .admit_pool_runtime(&authority.origin.claim, &authority.attachment, &runtime)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        AdapterError::RuntimeStartupHold(cma_sandbox_contract::error::RuntimeStartupFailure::new(
            cma_sandbox_contract::error::RuntimeStartupFailureClass::ExitedBeforeServing,
            3,
        ))
    );
    let member_watch = format!("WATCH {MEMBERS}");
    let watched = || {
        fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(call, _)| call == &member_watch)
    };
    assert!(!watched());

    req.wait_for_member_ready = true;
    req.bind_timeout = Duration::from_millis(250);
    assert_eq!(
        fixture.client.claim_and_adopt_once(&req).await.unwrap_err(),
        AdapterError::Unavailable("native v2 Sandbox timed out waiting for readiness".into())
    );
    assert!(watched());
}

#[tokio::test]
async fn mock_adapter_supports_delayed_convergence_fault_injection_and_full_lifecycle() {
    let mock = MockNativePoolControlV2::new("cma-test", "staging");
    let mut cfg = super::super::tests::config();
    cfg.deployment = "staging".into();
    let s = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&cfg);
    let config_sha256 = model::digest(&cfg, &s).unwrap();
    let req = PoolReconcileSpec {
        config_sha256: config_sha256.clone(),
        spec: s,
        pod_policy,
        target_replicas: 2,
        fence: PoolFenceMetadata {
            op_id: "op-1".into(),
            op_fence: 2,
            release_seq: 1,
        },
    };

    // Delayed convergence -> select_cached stays None until readiness advances.
    mock.inject_reconcile_fault(MockWarmPoolFault::DelayedConvergence {
        ready_replicas: 0,
        observed: false,
    });
    let st = mock
        .reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
        .await
        .unwrap();
    assert!(!st.observed);
    assert!(mock.select_cached(&config_sha256).is_none());

    mock.set_pool_readiness(&config_sha256, 2, true);
    let binding = mock.select_cached(&config_sha256).unwrap();

    // Fault queue: 409, 412, WatchDisconnect, PartialApply, SupersededFence.
    mock.inject_reconcile_fault(MockWarmPoolFault::Http409Conflict);
    assert!(matches!(
        mock.reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
            .await,
        Err(AdapterError::Unavailable(_))
    ));
    mock.inject_reconcile_fault(MockWarmPoolFault::Http412PreconditionFailed);
    assert!(matches!(
        mock.reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
            .await,
        Err(AdapterError::Unavailable(_))
    ));
    mock.inject_reconcile_fault(MockWarmPoolFault::WatchDisconnect);
    assert!(mock
        .reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
        .await
        .is_err());
    assert_eq!(mock.watch_disconnect_count(), 1);
    mock.inject_reconcile_fault(MockWarmPoolFault::PartialApply);
    assert!(mock
        .reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
        .await
        .is_err());

    // Stale fence rejected automatically by mock watermark.
    let mut stale = req.clone();
    stale.fence.op_fence = 1;
    let mut stale_trace = PoolReconcileTrace::default();
    assert_eq!(
        mock.reconcile_pool_target_v2(&stale, &mut stale_trace)
            .await
            .unwrap_err(),
        AdapterError::NativePoolTargetSuperseded
    );
    // The mock reports the refusal it decided, and attempted no write.
    assert!(stale_trace.writes_attempted.is_empty());
    assert_eq!(
        stale_trace.pool,
        Some(PoolWriteDecision::RefusedStaleFence {
            pool_uid: Some(binding.uid.clone()),
            held_fence: 1,
            observed_fence: 2,
        })
    );

    // Claim + delayed cleanup + 3-step retirement.
    let claim_req = request(binding.clone());
    let claim_name = v2_claim_name(
        "staging",
        &claim_req.home.sandbox_id,
        claim_req.runtime_generation,
    );
    let claim_key = "d".repeat(64);
    let auth = mock
        .claim_and_adopt_once(&V2ClaimRequest {
            wait_for_member_ready: true,
            claim: claim_req,
            fence: V2ClaimFence {
                op_id: "op-c".into(),
                op_fence: 1,
                claim_key: claim_key.clone(),
                claim_name: claim_name.clone(),
            },
            bind_timeout: Duration::from_secs(1),
        })
        .await
        .unwrap();
    assert!(auth.sandbox_ready);
    mock.set_claim_termination_polls(&claim_name, 1);
    let empty_cp = AbortedClaimCheckpoint::default();
    assert_eq!(
        mock.delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &empty_cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::StillTerminating
    );
    assert!(matches!(
        mock.delete_aborted_claim_and_confirm_absent(&claim_name, &claim_key, &empty_cp)
            .await
            .unwrap(),
        AbortedClaimAbsence::ConfirmedAbsent { .. }
    ));

    assert_eq!(
        mock.retire_pool_v2(
            &config_sha256,
            Some(&binding.uid),
            Some(&binding.template_uid)
        )
        .await
        .unwrap(),
        PoolRemovalStatus::PendingPoolDeletion
    );
    assert_eq!(
        mock.retire_pool_v2(
            &config_sha256,
            Some(&binding.uid),
            Some(&binding.template_uid)
        )
        .await
        .unwrap(),
        PoolRemovalStatus::PendingTemplateDeletion
    );
    assert_eq!(
        mock.retire_pool_v2(
            &config_sha256,
            Some(&binding.uid),
            Some(&binding.template_uid)
        )
        .await
        .unwrap(),
        PoolRemovalStatus::Removed
    );
    assert_eq!(mock.list_calls(), 0);
}

/// One FP2 observation, owned so the test can compare it after adoption.
#[cfg(feature = "qualification-hooks")]
#[derive(Debug, PartialEq, Eq)]
struct RecordedClaim {
    claim_key: String,
    claim_name: String,
    claim_uid: String,
    sandbox_id: String,
    pool_id: String,
    op_id: String,
    op_fence: u64,
}

#[cfg(feature = "qualification-hooks")]
static CLAIMS_CREATED: std::sync::Mutex<Vec<RecordedClaim>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "qualification-hooks")]
struct ClaimRecorder;

#[cfg(feature = "qualification-hooks")]
#[async_trait::async_trait]
impl cma_sandbox_contract::warm_pool_qualification::ClaimCreatedHook for ClaimRecorder {
    async fn claim_created(&self, claim: cma_sandbox_contract::warm_pool_qualification::CreatedClaim<'_>) {
        CLAIMS_CREATED.lock().unwrap().push(RecordedClaim {
            claim_key: claim.claim_key.to_owned(),
            claim_name: claim.claim_name.to_owned(),
            claim_uid: claim.claim_uid.to_owned(),
            sandbox_id: claim.sandbox_id.to_owned(),
            pool_id: claim.pool_id.to_owned(),
            op_id: claim.op_id.to_owned(),
            op_fence: claim.op_fence,
        });
    }
}

#[tokio::test]
async fn live_zero_confirmation_requires_the_current_generation_and_both_uids() {
    let f = Fixture::new().await;
    let spec = v2_spec();
    let req = PoolReconcileSpec {
        config_sha256: model::digest(&f.client.config, &spec).unwrap(),
        spec,
        pod_policy: NativePoolPodPolicy::from(&f.client.config),
        target_replicas: 0,
        fence: PoolFenceMetadata {
            op_id: "zero".into(),
            op_fence: 4,
            release_seq: 1,
        },
    };
    let binding = f
        .client
        .reconcile_pool_target_v2(&req, &mut PoolReconcileTrace::default())
        .await
        .unwrap()
        .binding;
    let publish = |ready: u32, current: bool| {
        f.edit("sandboxwarmpools", &binding.name, |row| {
            let generation = if current {
                row["metadata"]["generation"].clone()
            } else {
                json!(0)
            };
            row["status"] = json!({"observedGeneration":generation,"readyReplicas":ready});
        });
    };
    publish(1, true);
    assert!(!f.client.confirm_bound_zero(&binding).await.unwrap());
    publish(0, false);
    assert!(!f.client.confirm_bound_zero(&binding).await.unwrap());
    publish(0, true);
    assert!(f.client.confirm_bound_zero(&binding).await.unwrap());

    f.edit("sandboxwarmpools", &binding.name, |row| {
        row["spec"]["replicas"] = json!(1);
    });
    assert!(!f.client.confirm_bound_zero(&binding).await.unwrap());
    f.edit("sandboxwarmpools", &binding.name, |row| {
        row["spec"]["replicas"] = json!(0);
    });
    for (resource, name) in [
        ("sandboxwarmpools", binding.name.as_str()),
        ("sandboxtemplates", binding.template_name.as_str()),
    ] {
        f.edit(resource, name, |row| {
            row["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
        });
        assert!(!f.client.confirm_bound_zero(&binding).await.unwrap());
        f.edit(resource, name, |row| {
            row["metadata"]
                .as_object_mut()
                .unwrap()
                .remove("deletionTimestamp");
        });
    }
    assert!(f.client.confirm_bound_zero(&binding).await.unwrap());

    // Return the original fully valid object under a different requested name. The
    // verification still sees the original identity, so only the requested name differs.
    for pool_alias in [true, false] {
        let mut requested = binding.clone();
        let (resource, original, alias) = if pool_alias {
            ("sandboxwarmpools", &binding.name, &mut requested.name)
        } else {
            ("sandboxtemplates", &binding.template_name, &mut requested.template_name)
        };
        alias.push_str("-alias");
        let original_row = f.row(resource, original);
        let alias_path = format!("{}/{resource}/{alias}", prefix());
        f.state.lock().unwrap().read_replies.push_back((alias_path, 200, original_row));
        assert!(!f.client.confirm_bound_zero(&requested).await.unwrap());
        assert!(f.state.lock().unwrap().read_replies.is_empty());
    }

    let mut changed_spec = binding.clone();
    changed_spec.spec.memory_mib += 1;
    assert!(!f.client.confirm_bound_zero(&changed_spec).await.unwrap());
    let mut changed_policy = binding.clone();
    changed_policy.pod_policy.service_account.push_str("-different");
    assert!(!f.client.confirm_bound_zero(&changed_policy).await.unwrap());
    let mut changed_digest = binding.clone();
    changed_digest.config_sha256.push('0');
    assert!(!f.client.confirm_bound_zero(&changed_digest).await.unwrap());

    let mut replaced = binding.clone();
    replaced.template_uid.push_str("-different");
    assert!(!f.client.confirm_bound_zero(&replaced).await.unwrap());
    let mut replaced = binding;
    replaced.uid.push_str("-different");
    assert!(!f.client.confirm_bound_zero(&replaced).await.unwrap());
}
