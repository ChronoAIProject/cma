use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use cma_sandbox_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxConfig, NativePoolBinding, NativePoolClaim,
    NativePoolClaimRequest, NativePoolCleanup, NativePoolPodPolicy, NativePoolSpec,
};
use cma_sandbox_adapter::{
    provider_request_digest, AdapterError, HomeVolumePolicy, HomeVolumeRequest, RuntimeImage,
};
use http::{Method, Request, Response};
use kube::client::Body;
use serde_json::{json, Value};

const CLAIM_API: &str = "extensions.agents.x-k8s.io/v1beta1";

fn cleanup_fixture() -> (AgentSandboxConfig, NativePoolCleanup) {
    let config = AgentSandboxConfig {
        namespace: "test".into(),
        deployment: "fixture".into(),
        runtime_class: None,
        service_account: "fixture".into(),
        image_pull_secrets: vec![],
        template_network_policy: None,
        template_fs_group_change_policy: None,
        native_claim_guard_enabled: false,
        native_resume_placement_enabled: false,
        runtime_startup_breaker_enabled: false,
        control_key: "fixture".repeat(8),
    };
    let home = HomeVolumePolicy {
        mode: Default::default(),
        storage_class: "test-home".into(),
        capacity_gib: 4,
        template_name: "seed".into(),
        template_generation: "seed-uid".into(),
    };
    let spec = NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: RuntimeImage {
            uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
            labels: BTreeMap::from([
                ("dev.chrono.cma.runtime-contract".into(), "4".into()),
                (
                    cma_sandbox_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
                    "1".into(),
                ),
            ]),
        },
        cpu_millis: 750,
        memory_mib: 1536,
        home: home.clone(),
    };
    let policy = NativePoolPodPolicy::from(&config);
    let digest = provider_request_digest(&(
        "native-pool-v1",
        "test",
        "fixture",
        &policy.runtime_class,
        &policy.service_account,
        &policy.image_pull_secrets,
        &spec,
    ))
    .unwrap();
    let request = NativePoolClaimRequest {
        home: HomeVolumeRequest {
            scope: None,
            volume_id: "home-one".into(),
            sandbox_id: "sbx_one".into(),
            policy: home,
        },
        pool: NativePoolBinding {
            spec,
            pod_policy: policy,
            name: format!("cma-pool-{}", &digest[..48]),
            uid: "pool-uid".into(),
            template_name: format!("cma-template-{}", &digest[..48]),
            template_uid: "template-uid".into(),
            config_sha256: digest,
        },
        runtime_generation: 1,
    };
    let claim_digest = provider_request_digest(&("fixture", "sbx_one", 1_u64)).unwrap();
    let plan = NativePoolCleanup {
        claim: Some(NativePoolClaim {
            request: request.clone(),
            name: format!("cma-claim-{}", &claim_digest[..48]),
            uid: "claim-uid".into(),
            resource_version: "7".into(),
            sandbox_name: None,
        }),
        request,
        members: vec![],
    };
    (config, plan)
}

#[tokio::test]
async fn cleanup_watch_requires_affirmative_pod_absence() {
    let (config, plan) = cleanup_fixture();
    let orphan = format!("cma-claim-{}", "c".repeat(48));
    let unrelated = json!({"type": "ADDED", "object": {"apiVersion": "v1", "kind": "Pod", "metadata": {
        "name": orphan, "namespace": "test", "uid": "foreign-pod",
        "labels": {"agents.x-k8s.io/claim-uid": "foreign-claim-uid"},
        "ownerReferences": [{"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
            "name": orphan, "uid": "foreign-member-uid", "controller": true}]
    }}});
    let mut owned = unrelated.clone();
    owned["object"]["metadata"]["ownerReferences"] = json!([{
        "apiVersion": CLAIM_API, "kind": "SandboxClaim", "name": plan.claim.as_ref().unwrap().name,
        "uid": "other-uid", "controller": true
    }]);
    let mut incomplete = unrelated.clone();
    incomplete["object"]["metadata"]["uid"] = json!("");
    let mut live_update = unrelated.clone();
    live_update["type"] = json!("MODIFIED");
    let mut short_suffix = unrelated.clone();
    let short_orphan = format!("cma-claim-{}", "c".repeat(47));
    short_suffix["object"]["metadata"]["name"] = json!(short_orphan);
    short_suffix["object"]["metadata"]["ownerReferences"][0]["name"] = json!(short_orphan);
    let mut ambiguous = unrelated.clone();
    let second = ambiguous["object"]["metadata"]["ownerReferences"][0].clone();
    ambiguous["object"]["metadata"]["ownerReferences"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let end = |version: &str| {
        json!({"type": "BOOKMARK", "object": {"apiVersion": "v1",
        "kind": "Pod", "metadata": {"resourceVersion": version,
            "annotations": {"k8s.io/initial-events-end": "true"}}}})
    };
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let live_parent = Arc::new(Mutex::new(None::<Value>));
    let service = tower::service_fn({
        let events = Arc::clone(&events);
        let live_parent = Arc::clone(&live_parent);
        let parent_path =
            format!("/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/{orphan}");
        move |request: Request<Body>| {
            let events = Arc::clone(&events);
            let parent = if request.uri().path() == parent_path {
                live_parent.lock().unwrap().clone()
            } else {
                None
            };
            async move {
                assert_eq!(request.method(), http::Method::GET);
                let (status, payload) = if request.uri().path() == "/api/v1/namespaces/test/pods" {
                    assert!(request
                        .uri()
                        .query()
                        .unwrap()
                        .contains("sendInitialEvents=true"));
                    let payload = events
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|row| format!("{row}\n"))
                        .collect::<String>();
                    (200, payload)
                } else if let Some(parent) = parent {
                    (200, parent.to_string())
                } else {
                    (
                        404,
                        json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                        "reason": "NotFound", "message": "fixture object absent", "code": 404})
                        .to_string(),
                    )
                };
                Ok::<_, std::io::Error>(
                    Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(payload.into_bytes()))
                        .unwrap(),
                )
            }
        }
    });
    let sandbox =
        AgentSandboxClient::new(kube::Client::new(service, "test"), config, "fixture").unwrap();
    for (rows, refusal) in [
        (vec![], Some("incomplete initial Pod ownership watch")),
        (
            vec![end("0")],
            Some("incomplete initial Pod ownership watch"),
        ),
        (
            vec![live_update, end("41")],
            Some("incomplete initial Pod ownership watch"),
        ),
        (
            vec![incomplete, end("41")],
            Some("incomplete Pod ownership metadata"),
        ),
        (
            vec![owned, end("41")],
            Some("native member Pods remain present"),
        ),
        (
            vec![ambiguous, end("41")],
            Some("native Pod parent finality remains uncertain"),
        ),
        (
            vec![short_suffix, end("41")],
            Some("native Pod parent finality remains uncertain"),
        ),
        (vec![unrelated.clone(), end("41")], None),
    ] {
        *events.lock().unwrap() = rows;
        match refusal {
            Some(expected) => assert!(matches!(
                sandbox.warm_pools().cleanup(&plan).await,
                Err(AdapterError::Unavailable(actual)) if actual == expected
            )),
            None => sandbox.warm_pools().cleanup(&plan).await.unwrap(),
        }
    }

    *events.lock().unwrap() = vec![unrelated, end("41")];
    let parent = json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
    "metadata": {"namespace": "test", "name": orphan, "uid": "foreign-member-uid",
        "ownerReferences": [{"apiVersion": CLAIM_API, "kind": "SandboxWarmPool", "controller": true,
            "name": "other-pool", "uid": "other-pool-uid"}]
    }});
    for (path, wrong) in [
        ("/metadata/namespace", json!("another")),
        ("/metadata/name", json!("another")),
        ("/metadata/uid", json!("replacement")),
        ("/metadata/ownerReferences/0/kind", json!("Sandbox")),
        ("/metadata/ownerReferences/0/controller", json!(false)),
        (
            "/metadata/ownerReferences/0/apiVersion",
            json!("agents.x-k8s.io/v1beta1"),
        ),
        (
            "/metadata/ownerReferences/0/name",
            json!(plan.claim.as_ref().unwrap().name),
        ),
        ("/metadata/ownerReferences/0/uid", json!("claim-uid")),
        ("/metadata/ownerReferences/0/uid", json!("not-a-dns-label!")),
        ("/metadata/ownerReferences", json!([])),
    ] {
        let mut candidate = parent.clone();
        *candidate.pointer_mut(path).unwrap() = wrong;
        *live_parent.lock().unwrap() = Some(candidate);
        assert_eq!(
            sandbox.warm_pools().cleanup(&plan).await.unwrap_err(),
            AdapterError::Unavailable("native Pod parent finality remains uncertain".into()),
            "{path}",
        );
    }
    *live_parent.lock().unwrap() = Some(parent);
    sandbox.warm_pools().cleanup(&plan).await.unwrap();

    for (pod_count, complete) in [(10_000, true), (10_001, false)] {
        let mut rows: Vec<_> = (0..pod_count).map(|i| json!({
            "type": "ADDED", "object": {"apiVersion": "v1", "kind": "Pod", "metadata": {
                "name": format!("unrelated-{i}"), "namespace": "test", "uid": format!("uid-{i}")
            }}
        })).collect();
        rows.push(end("41"));
        *events.lock().unwrap() = rows;
        let result = sandbox.warm_pools().cleanup(&plan).await;
        if complete {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err(),
                AdapterError::Unavailable("incomplete initial Pod ownership watch".into())
            );
        }
    }
}

#[tokio::test]
async fn claim_observation_and_deletion_preserve_retained_authority() {
    let (config, plan) = cleanup_fixture();
    let mut claim = plan.claim.unwrap();
    let digest = provider_request_digest(&claim.request).unwrap();
    let response = json!({
        "apiVersion": CLAIM_API, "kind": "SandboxClaim",
        "metadata": {
            "namespace": "test", "name": claim.name, "uid": claim.uid, "resourceVersion": "19",
            "labels": {"cma/control-plane": "fixture"},
            "annotations": {"cma/native-pool-config": digest,
                "cma/pool-claim-request": serde_json::to_string(&claim.request).unwrap()}
        },
        "spec": {"warmPoolRef": {"name": claim.request.pool.name}},
        "status": {"sandbox": {"name": "member"}},
    });
    let actual = Arc::new(Mutex::new(response.clone()));
    let requests = Arc::new(Mutex::new(Vec::<(Method, Value)>::new()));
    let service = tower::service_fn({
        let actual = Arc::clone(&actual);
        let requests = Arc::clone(&requests);
        let expected = format!(
            "/apis/{CLAIM_API}/namespaces/test/sandboxclaims/{}",
            claim.name
        );
        move |request: Request<Body>| {
            let actual = Arc::clone(&actual);
            let requests = Arc::clone(&requests);
            assert_eq!(request.uri().path(), expected);
            async move {
                let method = request.method().clone();
                let body = request.into_body().collect_bytes().await.unwrap();
                let (recorded, reply) = match method {
                    Method::GET => (Value::Null, actual.lock().unwrap().clone()),
                    Method::DELETE => (
                        serde_json::from_slice(&body).unwrap(),
                        json!({"apiVersion": "v1", "kind": "Status", "status": "Success"}),
                    ),
                    _ => panic!("unexpected Claim method {method}"),
                };
                requests.lock().unwrap().push((method, recorded));
                Ok::<_, std::io::Error>(
                    Response::builder()
                        .status(200)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&reply).unwrap()))
                        .unwrap(),
                )
            }
        }
    });
    let client =
        AgentSandboxClient::new(kube::Client::new(service, "test"), config, "fixture").unwrap();
    let pools = client.warm_pools();
    let observed = pools.observe_claim(&claim).await.unwrap();
    assert_eq!(observed.sandbox_name.as_deref(), Some("member"));
    assert_eq!(observed.uid, "claim-uid");
    assert_eq!(observed.resource_version, "19");
    claim = observed;

    actual.lock().unwrap()["metadata"]["uid"] = json!("replacement");
    assert_eq!(
        pools.observe_claim(&claim).await.unwrap_err(),
        AdapterError::Rejected("native claim UID changed".into())
    );
    assert_eq!(
        pools.delete_claim(&claim).await.unwrap_err(),
        AdapterError::Rejected("native claim UID changed before deletion".into())
    );
    *actual.lock().unwrap() = response.clone();
    actual.lock().unwrap()["status"]["sandbox"]["name"] = json!("other-member");
    assert_eq!(
        pools.observe_claim(&claim).await.unwrap_err(),
        AdapterError::Rejected("native claim changed its assigned Sandbox".into())
    );
    assert_eq!(
        pools.delete_claim(&claim).await.unwrap_err(),
        AdapterError::Rejected("native claim changed its assigned Sandbox before deletion".into())
    );
    assert!(requests
        .lock()
        .unwrap()
        .iter()
        .all(|(method, _)| method == Method::GET));

    *actual.lock().unwrap() = response;
    pools.delete_claim(&claim).await.unwrap();
    let requests = requests.lock().unwrap();
    assert_eq!(requests[requests.len() - 2], (Method::GET, Value::Null));
    assert_eq!(
        requests.last().unwrap(),
        &(
            Method::DELETE,
            json!({
                "propagationPolicy": "Foreground",
                "preconditions": {"uid": "claim-uid", "resourceVersion": "19"}
            })
        )
    );
}
