//! Contract tests verifying WatchList single-object reads and event-driven Watch readiness
//! waits issue ZERO Kubernetes `GET` or `LIST` calls under Warm Pool v2 reflector mode.
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::fixture::{prefix, Fixture};
use super::fixture_watch::WatchScript;
use super::home_tests::{MEMBER, VOLUME};
use super::tests::{request, spec};
use super::{
    model, runtime_tests, v2_claim_name, NativePoolControlV2, NativePoolPodPolicy, NativePoolSpec,
    PoolFenceMetadata, PoolProjection, PoolReconcileSpec, PoolReconcileTrace, PoolReflectorCache,
    V2ClaimFence, V2ClaimRequest,
};
use crate::{AdapterError, HomeVolumeMode, RuntimeHandle};

fn v2_spec() -> NativePoolSpec {
    let mut s = spec();
    s.home.mode = HomeVolumeMode::NativeVctFullHomeV2;
    s.home.template_name.clear();
    s.home.template_generation.clear();
    s.image.labels.insert(
        crate::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
        "2".into(),
    );
    s
}

#[tokio::test]
async fn watchlist_single_object_reads_existing_and_absent_with_zero_gets() {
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

    let sandboxes_path = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";
    let target_handle = RuntimeHandle("agent-sandbox:warm-member:member-uid".into());
    fixture.state.lock().unwrap().calls.clear();

    // 1. Absent object returns Ok(None) immediately upon k8s.io/initial-events-end bookmark.
    assert!(client.get(&target_handle).await.unwrap().is_none());

    // 2. Existing object returns Ok(Some(obj)) immediately upon WatchEvent::Added.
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
        .expect("existing Sandbox should be returned by WatchList read");
    assert_eq!(found.metadata.uid.as_deref(), Some("member-uid"));

    // 3. Premature EOF before initial-events-end bookmark fails closed instead of false 404.
    fixture
        .state
        .lock()
        .unwrap()
        .watch
        .push_script(sandboxes_path, WatchScript::Events(vec![]));
    let missing_handle = RuntimeHandle("agent-sandbox:unconfirmed-member:other-uid".into());
    assert!(matches!(
        client.get(&missing_handle).await,
        Err(AdapterError::Unavailable(_))
    ));

    // 4. Unexpected metadata.name in WatchList stream fails closed.
    fixture.state.lock().unwrap().watch.push_script(
        sandboxes_path,
        WatchScript::Events(vec![json!({
            "type": "ADDED",
            "object": {
                "apiVersion": "agents.x-k8s.io/v1beta1",
                "kind": "Sandbox",
                "metadata": {
                    "name": "spoofed-member",
                    "namespace": "cma-test",
                    "uid": "other-uid",
                    "resourceVersion": "43",
                    "labels": { super::OWNER_LABEL: "cma-test" },
                },
            }
        })]),
    );
    assert!(matches!(
        client.get(&missing_handle).await,
        Err(AdapterError::Unavailable(_))
    ));

    let state = fixture.state.lock().unwrap();
    assert!(
        state
            .calls
            .iter()
            .all(|(call, _)| !call.starts_with("GET ")),
        "expected ZERO HTTP GET calls in reflector WatchList mode, got {:?}",
        state.calls
    );
    assert!(state.list_queries.is_empty());
}

#[tokio::test]
async fn wpv2_reflector_mode_claim_adopt_prove_and_slow_pod_readiness_issue_zero_gets() {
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

    // Clear startup sync calls; everything from here on must emit ZERO GETs and ZERO LISTs!
    fixture.state.lock().unwrap().calls.clear();
    fixture.state.lock().unwrap().list_queries.clear();

    // Verify fence bump with unchanged target_replicas (startup steady-state reconcile) emits 0 GETs!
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
        // Delay PVC creation slightly after Sandbox binding so WatchList read sees initial 404
        // bookmark and `wait_volume_created(..., use_watch_only = true)` resolves via WatchList!
        tokio::time::sleep(Duration::from_millis(15)).await;
        let mut locked = state_bg.lock().unwrap();
        locked.rows.insert(VOLUME.into(), volume);
        locked.watch.notify.notify_waiters();
    });

    let authority = v2_pools
        .claim_and_adopt_once(&V2ClaimRequest {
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

    let proof = v2_client
        .native_runtime_proof(&runtime_handle, &runtime_req, &authority.attachment)
        .await
        .unwrap();
    assert_eq!(proof.pod().pod_uid, "pod-uid-1");

    let calls = fixture.state.lock().unwrap().calls.clone();
    let get_calls: Vec<_> = calls
        .iter()
        .filter(|(call, _)| call.starts_with("GET "))
        .collect();
    assert!(
        get_calls.is_empty(),
        "WPv2 reflector mode must issue ZERO HTTP GETs across reconcile, claim, adopt, prove, and slow Pod readiness; got {get_calls:?}"
    );
    assert!(fixture.state.lock().unwrap().list_queries.is_empty());
    handle.shutdown();
}
