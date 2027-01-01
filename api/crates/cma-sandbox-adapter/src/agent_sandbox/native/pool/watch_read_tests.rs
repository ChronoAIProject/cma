//! Named reads and event-driven readiness with the Warm Pool v2 reflector.
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::fixture::{prefix, Fixture};
use super::home_tests::{MEMBER, VOLUME};
use super::tests::{request, spec};
use super::{
    model, runtime_tests, v2_claim_name, NativePoolControlV2, NativePoolPodPolicy, NativePoolSpec,
    PoolFenceMetadata, PoolProjection, PoolReconcileSpec, PoolReconcileTrace, PoolReflectorCache,
    V2ClaimFence, V2ClaimRequest,
};
use crate::{HomeVolumeMode, RuntimeHandle};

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

#[tokio::test]
async fn reflector_mode_reads_each_named_sandbox_with_one_get() {
    let fixture = Fixture::new().await;
    fixture.reject_forbidden_lists();
    let cache = Arc::new(PoolReflectorCache::from_projection(PoolProjection {
        pools_synced: true,
        templates_synced: true,
        netpols_synced: true,
        ..PoolProjection::default()
    }));
    let client = runtime_tests::client(&fixture, false).with_warm_pool_v2_reflector(cache);
    assert!(client.has_reflector());

    let target_handle = RuntimeHandle("agent-sandbox:warm-member:member-uid".into());
    fixture.state.lock().unwrap().calls.clear();

    assert!(client.get(&target_handle).await.unwrap().is_none());

    fixture.state.lock().unwrap().rows.insert(
        MEMBER.into(),
        json!({
            "apiVersion": "agents.x-k8s.io/v1beta1",
            "kind": "Sandbox",
            "metadata": {
                "name": "warm-member",
                "namespace": "cma-test",
                "uid": "member-uid",
                "resourceVersion": "42",
                "labels": { super::OWNER_LABEL: "cma-test" },
            },
            "spec": { "operatingMode": "Running" },
        }),
    );
    let found = client
        .get(&target_handle)
        .await
        .unwrap()
        .expect("existing Sandbox should be returned");
    assert_eq!(found.metadata.uid.as_deref(), Some("member-uid"));

    let state = fixture.state.lock().unwrap();
    let expected = format!("GET {MEMBER}");
    let calls: Vec<_> = state.calls.iter().map(|(call, _)| call.as_str()).collect();
    assert_eq!(calls, [expected.as_str(), expected.as_str()]);
    assert!(state.list_queries.is_empty());
}

#[tokio::test]
async fn reflector_mode_adopts_with_named_reads_and_watches_for_pod_readiness() {
    let fixture = Fixture::new().await;
    fixture.reject_forbidden_lists();
    let s = v2_spec();
    let pod_policy = NativePoolPodPolicy::from(&fixture.client.config);
    let config_sha256 = model::digest(&fixture.client.config, &s).unwrap();
    let status = fixture
        .client
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: config_sha256.clone(),
                spec: s.clone(),
                pod_policy: pod_policy.clone(),
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-wpv2-init".into(),
                    op_fence: 1,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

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
    let v2_client = runtime_tests::client(&fixture, false).with_warm_pool_v2_reflector(cache);

    fixture.state.lock().unwrap().calls.clear();
    fixture.state.lock().unwrap().list_queries.clear();

    v2_pools
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256,
                spec: s.clone(),
                pod_policy,
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: "op-wpv2-startup-reconcile".into(),
                    op_fence: 2,
                    release_seq: 1,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();

    let mut claim_req = request(status.binding.clone());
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
    let claim_name = v2_claim_name(
        &fixture.client.config.deployment,
        &claim_req.home.sandbox_id,
        claim_req.runtime_generation,
    );
    let claim_key = "a".repeat(64);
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
    let state_bg = fixture.state.clone();
    let claim_name_bg = claim_name.clone();
    let claim_path_bg = claim_path.clone();
    let binder = tokio::spawn(async move {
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
                        "status": {"conditions": [{"type": "Ready", "status": "True", "observedGeneration": 1}]}
                    });
                    locked.rows.insert(MEMBER.into(), member);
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
        // The PVC can appear after its Sandbox has bound.
        tokio::time::sleep(Duration::from_millis(15)).await;
        let mut locked = state_bg.lock().unwrap();
        locked.rows.insert(VOLUME.into(), volume);
        locked.watch.notify.notify_waiters();
    });

    let authority = v2_pools
        .claim_and_adopt_once(&V2ClaimRequest {
            wait_for_member_ready: true,
            claim: claim_req,
            fence: V2ClaimFence {
                op_id: "op-wpv2-claim".into(),
                op_fence: 1,
                claim_key,
                claim_name,
            },
            bind_timeout: Duration::from_secs(3),
        })
        .await
        .unwrap();
    binder.await.unwrap();
    assert!(authority.sandbox_ready);
    {
        let state = fixture.state.lock().unwrap();
        for path in [MEMBER, VOLUME] {
            let expected = format!("GET {path}");
            assert_eq!(
                state
                    .calls
                    .iter()
                    .filter(|(call, _)| call == &expected)
                    .count(),
                1,
                "{expected}"
            );
        }
    }

    let runtime_req = runtime_tests::request_with_spec(&authority.attachment, 1, &s);
    let runtime_handle = v2_client
        .admit_pool_runtime(&authority.origin.claim, &authority.attachment, &runtime_req)
        .await
        .unwrap();

    // Simulate slow-image pull: Pod is initially absent when wait_ready_for_create starts,
    // then appears Pending (ContainerCreating), then transitions to Running + Ready.
    let pod_path = "/api/v1/namespaces/cma-test/pods/warm-member";
    let tracking = crate::agent_sandbox::pods::name_hash("warm-member");
    let state_pod = fixture.state.clone();
    let image_uri = s.image.uri.clone();
    let pod_driver = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let pending_pod = json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": "warm-member",
                "namespace": "cma-test",
                "uid": "pod-uid-1",
                "resourceVersion": "70",
                "labels": {
                    super::OWNER_LABEL: "cma-test",
                    (crate::agent_sandbox::pods::TRACKING_LABEL): tracking,
                },
                "ownerReferences": [{
                    "apiVersion": "agents.x-k8s.io/v1beta1",
                    "kind": "Sandbox",
                    "name": "warm-member",
                    "uid": "member-uid",
                    "controller": true
                }]
            },
            "spec": { "containers": [{ "name": "runtime", "image": image_uri }] },
            "status": {
                "phase": "Pending",
                "containerStatuses": [{
                    "name": "runtime",
                    "image": image_uri,
                    "imageID": "",
                    "ready": false,
                    "restartCount": 0,
                    "state": { "waiting": { "reason": "ContainerCreating" } }
                }]
            }
        });
        {
            let mut locked = state_pod.lock().unwrap();
            locked.rows.insert(pod_path.into(), pending_pod);
            locked.watch.notify.notify_waiters();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        {
            let mut locked = state_pod.lock().unwrap();
            let pod = locked.rows.get_mut(pod_path).unwrap();
            pod["metadata"]["resourceVersion"] = json!("71");
            pod["status"] = json!({
                "phase": "Running",
                "podIP": "10.244.0.9",
                "conditions": [{ "type": "Ready", "status": "True" }],
                "containerStatuses": [{
                    "name": "runtime",
                    "image": image_uri,
                    "imageID": format!("docker-pullable://{image_uri}"),
                    "containerID": "containerd://0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                    "ready": true,
                    "restartCount": 0,
                    "state": { "running": { "startedAt": "2026-12-08T00:00:00Z" } }
                }]
            });
            locked.watch.notify.notify_waiters();
        }
    });

    fixture.state.lock().unwrap().calls.clear();
    let (member, _, binding) = v2_client
        .wait_ready_for_create(&runtime_handle)
        .await
        .unwrap();
    pod_driver.await.unwrap();
    assert_eq!(
        member.metadata.uid.as_deref(),
        Some(binding.sandbox_uid.as_str())
    );
    assert_eq!(binding.pod_uid, "pod-uid-1");
    assert_eq!(binding.pod_ip.to_string(), "10.244.0.9");

    let lifecycle_binding = v2_client
        .wait_ready(&runtime_handle, Duration::from_secs(3))
        .await
        .unwrap();
    assert_eq!(lifecycle_binding, binding);

    {
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| !call.starts_with("GET ")));
        assert!(state
            .calls
            .iter()
            .any(|(call, _)| call == "WATCH /api/v1/namespaces/cma-test/pods"));
    }

    let proof = v2_client
        .native_runtime_proof(&runtime_handle, &runtime_req, &authority.attachment)
        .await
        .unwrap();
    assert_eq!(proof.pod().pod_uid, "pod-uid-1");

    assert!(fixture.state.lock().unwrap().list_queries.is_empty());
    handle.shutdown();
}
