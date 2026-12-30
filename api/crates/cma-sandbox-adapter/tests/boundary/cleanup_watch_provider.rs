use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use http::{Method, Request, Response};
use kube::client::Body;
use cma_sandbox_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxConfig, NativePoolBinding, NativePoolClaim,
    NativePoolClaimRequest, NativePoolCleanup, NativePoolMember, NativePoolPodPolicy,
    NativePoolSpec,
};
use cma_sandbox_adapter::{
    provider_request_digest, AdapterError, HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest,
    HomeVolumeScope, RuntimeHandle, RuntimeImage, RuntimeProvisionReceipt,
};
use serde_json::{json, Value};

const CLAIM_API: &str = "extensions.agents.x-k8s.io/v1beta1";

#[tokio::test(start_paused = true)]
async fn retirement_receipt_requires_direct_pod_absence() {
    const SANDBOX: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/warm-member";
    const POD: &str = "/api/v1/namespaces/test/pods/warm-member";
    let (config, _) = cleanup_fixture(HomeVolumeMode::default());
    let annotations = BTreeMap::from([("fixture", "original")]);
    let member = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {"namespace": "test", "name": "warm-member", "uid": "member-uid",
            "resourceVersion": "19", "generation": 1, "annotations": annotations,
            "labels": {"cma/control-plane": "fixture"}},
        "spec": {"operatingMode": "Suspended"},
    });
    let scope =
        HomeVolumeScope::from_authority("agent-sandbox-v1beta1", &["fixture", "test", "fixture"])
            .unwrap();
    let original: RuntimeProvisionReceipt = serde_json::from_value(json!({
        "operation_id": "provision-original", "request_sha256": "a".repeat(64),
        "provider_response_sha256": "b".repeat(64),
        "handle": RuntimeHandle("agent-sandbox:warm-member:member-uid".into()),
        "incarnation": {"scope": scope, "namespace": "test", "name": "warm-member",
            "uid": "member-uid", "generation": 1, "binding_resource_version": "19",
            "identity_sha256": provider_request_digest(&(&annotations, &member["spec"])).unwrap()},
        "pre_dispatch_list_version": "absent-get",
    }))
    .unwrap();
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","code":404});
    let deleted = json!({"apiVersion":"v1","kind":"Status","status":"Success"});
    let pod = |namespace: &str, version: &str, owner: &str| {
        json!({"apiVersion":"v1","kind":"Pod","metadata":{
            "namespace":namespace,"name":"warm-member","uid":"pod-uid","resourceVersion":version,
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "name":"warm-member","uid":owner,"controller":true}]}})
    };
    for (reads, expected) in [
        (
            vec![
                (200, pod("test", "41", "member-uid")),
                (200, pod("test", "42", "another-member")),
            ],
            Ok("42"),
        ),
        (
            vec![(200, pod("test", "0", "another-member"))],
            Ok("absent-get"),
        ),
        (vec![(404, missing.clone())], Ok("absent-get")),
        (
            vec![(200, pod("foreign", "42", "member-uid"))],
            Err(AdapterError::Rejected(
                "native Pod is outside its namespace".into(),
            )),
        ),
    ] {
        let mut exchanges = VecDeque::from([
            (Method::GET, SANDBOX, 200, member.clone()),
            (Method::DELETE, SANDBOX, 200, deleted.clone()),
        ]);
        for (status, value) in reads {
            exchanges.push_back((Method::GET, SANDBOX, 404, missing.clone()));
            exchanges.push_back((Method::GET, POD, status, value));
        }
        let exchanges = Arc::new(Mutex::new(exchanges));
        let service = tower::service_fn({
            let exchanges = Arc::clone(&exchanges);
            move |request: Request<Body>| {
                let (method, path, status, payload) = exchanges
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected provider request");
                assert_eq!(request.method(), method);
                assert_eq!(request.uri().path(), path);
                assert!(request.uri().query().is_none_or(str::is_empty));
                async move {
                    Ok::<_, std::io::Error>(
                        Response::builder()
                            .status(status)
                            .header("content-type", "application/json")
                            .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                            .unwrap(),
                    )
                }
            }
        });
        let client = AgentSandboxClient::new(
            kube::Client::new(service, "test"),
            config.clone(),
            "fixture",
        )
        .unwrap();
        let result = client.finalize(&original, "delete-original").await;
        match expected {
            Ok(version) => assert_eq!(
                serde_json::to_value(result.unwrap()).unwrap()["absent_owned_pods_list_version"],
                version,
            ),
            Err(error) => assert_eq!(result.unwrap_err(), error),
        }
        assert!(exchanges.lock().unwrap().is_empty());
    }
}

fn cleanup_fixture(mode: HomeVolumeMode) -> (AgentSandboxConfig, NativePoolCleanup) {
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
    let native = mode == HomeVolumeMode::NativeVctFullHomeV2;
    let home = HomeVolumePolicy {
        mode,
        storage_class: "test-home".into(),
        capacity_gib: 4,
        template_name: if native { "" } else { "seed" }.into(),
        template_generation: if native { "" } else { "seed-uid" }.into(),
    };
    let mut labels = BTreeMap::from([
        ("dev.chrono.cma.runtime-contract".into(), "4".into()),
        (
            cma_sandbox_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
            "1".into(),
        ),
    ]);
    if native {
        labels.insert(
            cma_sandbox_adapter::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
            "2".into(),
        );
    }
    let spec = NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: RuntimeImage {
            uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
            labels,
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
            scope: native.then(|| {
                HomeVolumeScope::from_authority(
                    "native-vct-empty-v1",
                    &["fixture", "test", "fixture"],
                )
                .unwrap()
            }),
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
async fn cleanup_plan_keeps_original_member_and_storage_authority() {
    let (config, mut plan) = cleanup_fixture(HomeVolumeMode::default());
    let claim = plan.claim.as_mut().unwrap();
    claim.sandbox_name = Some("warm-member".into());
    plan.members.push(NativePoolMember::new(
        "warm-member".into(),
        "member-uid".into(),
        Some("retained-pvc".into()),
    ));
    let member = Arc::new(Mutex::new(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {
            "namespace": "test", "name": "warm-member", "uid": "member-uid", "resourceVersion": "19",
            "ownerReferences": [{"apiVersion": CLAIM_API, "kind": "SandboxClaim",
                "name": claim.name, "uid": claim.uid, "controller": true}]
        }
    })));
    let service = tower::service_fn({
        let member = Arc::clone(&member);
        move |request: Request<Body>| {
            assert_eq!(request.method(), Method::GET);
            let (status, reply) = if request.uri().path()
                == "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/warm-member"
            {
                (200, member.lock().unwrap().clone())
            } else {
                (
                    404,
                    json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                    "reason": "NotFound", "message": "fixture object absent", "code": 404}),
                )
            };
            async move {
                Ok::<_, std::io::Error>(
                    Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&reply).unwrap()))
                        .unwrap(),
                )
            }
        }
    });
    let sandbox =
        AgentSandboxClient::new(kube::Client::new(service, "test"), config, "fixture").unwrap();
    let current = sandbox.warm_pools().plan_cleanup(&plan).await.unwrap();
    assert_eq!(current.members, plan.members);
    assert_eq!(current.members[0].pvc_uid.as_deref(), Some("retained-pvc"));

    let original = member.lock().unwrap().clone();
    let owner = original["metadata"]["ownerReferences"][0].clone();
    for (path, changed) in [
        ("/apiVersion", json!("agents.x-k8s.io/v1")),
        ("/kind", json!("Unrelated")),
        ("/metadata/namespace", json!("other")),
        ("/metadata/name", json!("Invalid")),
        ("/metadata/uid", json!("Invalid")),
        ("/metadata/uid", Value::Null),
        ("/metadata/resourceVersion", json!("")),
        ("/metadata/resourceVersion", Value::Null),
        ("/metadata/ownerReferences", json!([])),
        ("/metadata/ownerReferences", json!([owner.clone(), owner])),
        (
            "/metadata/ownerReferences/0/apiVersion",
            json!("agents.x-k8s.io/v1beta1"),
        ),
        ("/metadata/ownerReferences/0/kind", json!("Sandbox")),
        ("/metadata/ownerReferences/0/name", json!("other-claim")),
        ("/metadata/ownerReferences/0/uid", json!("other-claim-uid")),
        ("/metadata/ownerReferences/0/controller", json!(false)),
        ("/metadata/ownerReferences/0/controller", Value::Null),
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(path).unwrap() = changed;
        *member.lock().unwrap() = invalid;
        assert_eq!(
            sandbox.warm_pools().plan_cleanup(&plan).await.unwrap_err(),
            AdapterError::Rejected("native cleanup member has another owner".into()),
            "{path}",
        );
    }
    let mut terminating = original.clone();
    terminating["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
    terminating["metadata"]["name"] = Value::Null;
    terminating["metadata"]["generateName"] = json!("warm-member");
    *member.lock().unwrap() = terminating;
    assert_eq!(
        sandbox
            .warm_pools()
            .plan_cleanup(&plan)
            .await
            .unwrap()
            .members,
        plan.members
    );

    let mut replaced = original;
    replaced["metadata"]["uid"] = json!("foreign-member");
    *member.lock().unwrap() = replaced;
    assert_eq!(
        sandbox.warm_pools().plan_cleanup(&plan).await.unwrap_err(),
        AdapterError::Rejected("native cleanup member was replaced".into())
    );
}

#[tokio::test]
async fn cleanup_reread_fences_member_delete() {
    const MEMBER: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/warm-member";
    let (config, mut plan) = cleanup_fixture(HomeVolumeMode::default());
    let claim = plan.claim.as_mut().unwrap();
    claim.sandbox_name = Some("warm-member".into());
    plan.members.push(NativePoolMember::new(
        "warm-member".into(),
        "member-uid".into(),
        None,
    ));
    let initial = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {"namespace": "test", "name": "warm-member", "uid": "member-uid",
            "resourceVersion": "19",
            "ownerReferences": [{"apiVersion": CLAIM_API, "kind": "SandboxClaim",
                "name": claim.name, "uid": claim.uid, "controller": true}]}
    });
    for (observed_uid, terminating, error) in [
        (
            "replacement-uid",
            true,
            Some(AdapterError::Rejected(
                "native cleanup member UID changed".into(),
            )),
        ),
        (
            "member-uid",
            true,
            Some(AdapterError::Unavailable(
                "native member deletion remains pending".into(),
            )),
        ),
        ("member-uid", false, None),
    ] {
        let mut reread = initial.clone();
        reread["metadata"]["uid"] = json!(observed_uid);
        reread["metadata"]["resourceVersion"] = json!("29");
        if terminating {
            reread["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
        }
        let member = Arc::new(Mutex::new((0, None::<Value>)));
        let service = tower::service_fn({
            let member = Arc::clone(&member);
            let initial = initial.clone();
            move |request: Request<Body>| {
                let member = Arc::clone(&member);
                let initial = initial.clone();
                let reread = reread.clone();
                async move {
                    let (parts, body) = request.into_parts();
                    let absent = json!({"apiVersion": "v1", "kind": "Status",
                        "status": "Failure", "reason": "NotFound", "code": 404});
                    let (status, payload) = match (parts.method, parts.uri.path()) {
                        (Method::GET, MEMBER) => {
                            let mut state = member.lock().unwrap();
                            state.0 += 1;
                            if state.1.is_some() {
                                (404, absent.to_string())
                            } else if state.0 == 1 {
                                (200, initial.to_string())
                            } else {
                                (200, reread.to_string())
                            }
                        }
                        (Method::DELETE, MEMBER) => {
                            let delete =
                                serde_json::from_slice(&body.collect_bytes().await.unwrap())
                                    .unwrap();
                            assert!(member.lock().unwrap().1.replace(delete).is_none());
                            (
                                200,
                                json!({"apiVersion": "v1", "kind": "Status", "status": "Success"})
                                    .to_string(),
                            )
                        }
                        (Method::GET, "/api/v1/namespaces/test/pods") => {
                            assert!(parts
                                .uri
                                .query()
                                .unwrap()
                                .contains("sendInitialEvents=true"));
                            let end = json!({"type": "BOOKMARK", "object": {"apiVersion": "v1", "kind": "Pod",
                                "metadata": {"resourceVersion": "41", "annotations": {"k8s.io/initial-events-end": "true"}}}});
                            (200, format!("{end}\n"))
                        }
                        (Method::GET, _) => (404, absent.to_string()),
                        (method, path) => panic!("unexpected cleanup request {method} {path}"),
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
        let client = AgentSandboxClient::new(
            kube::Client::new(service, "test"),
            config.clone(),
            "fixture",
        )
        .unwrap();
        let actual = client.warm_pools().cleanup(&plan).await;
        assert_eq!(actual.err(), error);
        let deletion = &member.lock().unwrap().1;
        if error.is_some() {
            assert!(deletion.is_none());
        } else {
            assert_eq!(
                deletion.as_ref(),
                Some(&json!({
                    "propagationPolicy": "Foreground",
                    "preconditions": {"uid": "member-uid", "resourceVersion": "29"},
                }))
            );
        }
    }
}

fn claim_response(claim: &NativePoolClaim) -> Value {
    let digest = provider_request_digest(&claim.request).unwrap();
    json!({
        "apiVersion": CLAIM_API, "kind": "SandboxClaim",
        "metadata": {
            "namespace": "test", "name": claim.name, "uid": claim.uid, "resourceVersion": "19",
            "labels": {"cma/control-plane": "fixture"},
            "annotations": {"cma/native-pool-config": digest,
                "cma/pool-claim-request": serde_json::to_string(&claim.request).unwrap()}
        },
        "spec": {"warmPoolRef": {"name": claim.request.pool.name}},
        "status": {"sandbox": {"name": "member"}},
    })
}

fn claim_list_page(version: Option<&str>, continuation: Option<&str>, items: Vec<Value>) -> Value {
    json!({
        "apiVersion": CLAIM_API, "kind": "SandboxClaimList",
        "metadata": {"resourceVersion": version, "continue": continuation},
        "items": items,
    })
}

fn claim_list_client(
    config: AgentSandboxConfig,
    responses: Vec<(Option<String>, Value)>,
) -> AgentSandboxClient {
    let responses = Mutex::new(VecDeque::from(responses));
    let service = tower::service_fn(move |request: Request<Body>| {
        assert_eq!(request.method(), Method::GET);
        assert_eq!(
            request.uri().path(),
            format!("/apis/{CLAIM_API}/namespaces/test/sandboxclaims"),
        );
        let continuation = request
            .uri()
            .query()
            .unwrap_or_default()
            .split('&')
            .find_map(|parameter| parameter.strip_prefix("continue="));
        let (expected, list) = responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected LIST");
        assert_eq!(continuation, expected.as_deref());
        async move {
            Ok::<_, std::io::Error>(
                Response::builder()
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&list).unwrap()))
                    .unwrap(),
            )
        }
    });
    AgentSandboxClient::new(kube::Client::new(service, "test"), config, "fixture").unwrap()
}

#[tokio::test]
async fn claim_inventory_reads_only_bounded_owned_records() {
    let (config, plan) = cleanup_fixture(HomeVolumeMode::default());
    let mut expected = plan.claim.unwrap();
    // Use canonical JSON so the subsequent Claim identity check can compare
    // the annotation with the exact recorded allocation.
    let base_size = serde_json::to_vec(&expected.request).unwrap().len();
    let pool = &mut expected.request.pool;
    // Each DNS name contributes two quotes and one separator, except the
    // first name, which has no separator.
    let bytes_with_separator = 131_072 - base_size + 1;
    let names = bytes_with_separator.div_ceil(66);
    let name_length = bytes_with_separator / names - 3;
    let extra_bytes = bytes_with_separator % names;
    pool.pod_policy.image_pull_secrets = (0..names)
        .map(|index| {
            let length = name_length + usize::from(index < extra_bytes);
            let mut name = format!("fixture-{index}");
            name.extend(std::iter::repeat_n('x', length - name.len()));
            name
        })
        .collect();
    let policy = &pool.pod_policy;
    let digest = provider_request_digest(&(
        "native-pool-v1",
        &config.namespace,
        &config.deployment,
        &policy.runtime_class,
        &policy.service_account,
        &policy.image_pull_secrets,
        &pool.spec,
    ))
    .unwrap();
    pool.name = format!("cma-pool-{}", &digest[..48]);
    pool.template_name = format!("cma-template-{}", &digest[..48]);
    pool.config_sha256 = digest;
    let bounded = claim_response(&expected);
    expected.resource_version = "19".into();
    expected.sandbox_name = Some("member".into());
    let annotation = &bounded["metadata"]["annotations"]["cma/pool-claim-request"];
    let mut record = annotation.as_str().unwrap().to_owned();
    assert_eq!(record.len(), 131_072);
    let mut oversized = bounded.clone();
    record.push(' ');
    oversized["metadata"]["annotations"]["cma/pool-claim-request"] = json!(record);

    let mut foreign = claim_response(&expected);
    foreign["metadata"]["uid"] = json!("foreign-uid");
    foreign["metadata"]["labels"]["cma/control-plane"] = json!("another-owner");
    foreign["metadata"]["annotations"]["cma/pool-claim-request"] = json!("invalid JSON");
    let mut missing = bounded.clone();
    missing["metadata"]["annotations"] = json!({});
    let client = claim_list_client(
        config,
        vec![
            (
                None,
                claim_list_page(Some("500"), None, vec![foreign, bounded]),
            ),
            (None, claim_list_page(Some("500"), None, vec![oversized])),
            (None, claim_list_page(Some("500"), None, vec![missing])),
        ],
    );
    let pools = client.warm_pools();
    assert_eq!(pools.inventory_claims().await.unwrap(), [expected]);
    for _ in 0..2 {
        assert_eq!(
            pools.inventory_claims().await.unwrap_err(),
            AdapterError::Rejected("native claim has no allocation request".into()),
        );
    }
}

#[tokio::test]
async fn claim_inventory_keeps_its_checkpoint_after_page_refusal() {
    let (config, plan) = cleanup_fixture(HomeVolumeMode::default());
    let mut expected = plan.claim.unwrap();
    let item = claim_response(&expected);
    expected.resource_version = "19".into();
    expected.sandbox_name = Some("member".into());
    let longest = "x".repeat(16_384);
    let oversized = "x".repeat(16_385);
    let mut responses = vec![
        (None, claim_list_page(Some("500"), Some("page-1"), vec![])),
        (Some("page-1".into()), claim_list_page(None, None, vec![])),
        (
            Some("page-1".into()),
            claim_list_page(Some(""), None, vec![]),
        ),
        (
            Some("page-1".into()),
            claim_list_page(Some("501"), None, vec![]),
        ),
        (
            Some("page-1".into()),
            claim_list_page(Some("500"), Some(&oversized), vec![item.clone()]),
        ),
        (
            Some("page-1".into()),
            claim_list_page(Some("500"), Some(&longest), vec![item]),
        ),
    ];
    let mut retained = longest;
    for page in 3..=99 {
        let continuation = format!("page-{page}");
        responses.push((
            Some(retained),
            claim_list_page(Some("500"), Some(&continuation), vec![]),
        ));
        retained = continuation;
    }
    for continuation in ["page-1", "page-100", ""] {
        responses.push((
            Some(retained.clone()),
            claim_list_page(Some("500"), Some(continuation), vec![]),
        ));
    }
    let client = claim_list_client(config, responses);
    let mut cursor = client.warm_pools().claim_inventory_cursor();
    assert!(cursor.advance().await.unwrap().is_none());
    for message in [
        "native cleanup inventory has no version",
        "native cleanup inventory has no version",
        "native cleanup inventory changed between pages",
        "native cleanup inventory did not advance",
    ] {
        assert_eq!(
            cursor.advance().await.unwrap_err(),
            AdapterError::Unavailable(message.into()),
        );
    }
    for _ in 2..=99 {
        assert!(cursor.advance().await.unwrap().is_none());
    }
    for message in [
        "native cleanup inventory did not advance",
        "native cleanup inventory exceeds its page bound",
    ] {
        assert_eq!(
            cursor.advance().await.unwrap_err(),
            AdapterError::Unavailable(message.into()),
        );
    }
    assert_eq!(cursor.advance().await.unwrap().unwrap(), [expected]);
}

#[tokio::test]
async fn claim_inventory_preserves_identity_limit_and_checkpoint() {
    let (config, plan) = cleanup_fixture(HomeVolumeMode::default());
    let mut expected = plan.claim.unwrap();
    let mut owned = claim_response(&expected);
    let foreign = |uid: Option<&str>| {
        json!({
            "apiVersion": CLAIM_API, "kind": "SandboxClaim",
            "metadata": {"uid": uid, "labels": {"cma/control-plane": "foreign"}}
        })
    };
    let mut responses = Vec::new();
    for page in 0..50 {
        let end = ((page + 1) * 200).min(9_999);
        let items = (page * 200..end)
            .map(|uid| foreign(Some(&format!("claim-{uid}"))))
            .collect();
        responses.push((
            (page > 0).then(|| format!("page-{page}")),
            claim_list_page(Some("500"), Some(&format!("page-{}", page + 1)), items),
        ));
    }
    let first = foreign(Some("page-50-new"));
    let duplicate = foreign(Some("claim-0"));
    for items in [
        vec![first.clone(), foreign(None)],
        vec![first.clone(), foreign(Some(""))],
        vec![first.clone(), duplicate],
        vec![first, foreign(Some("page-50-excess"))],
    ] {
        responses.push((
            Some("page-50".into()),
            claim_list_page(Some("500"), None, items),
        ));
    }
    owned["metadata"]["uid"] = json!("page-50-new");
    expected.uid = "page-50-new".into();
    expected.resource_version = "19".into();
    expected.sandbox_name = Some("member".into());
    responses.push((
        Some("page-50".into()),
        claim_list_page(Some("500"), None, vec![owned]),
    ));
    let client = claim_list_client(config, responses);
    let mut cursor = client.warm_pools().claim_inventory_cursor();
    for _ in 0..50 {
        assert!(cursor.advance().await.unwrap().is_none());
    }
    for message in [
        AdapterError::Rejected("native cleanup object has no UID".into()),
        AdapterError::Rejected("native cleanup object has no UID".into()),
        AdapterError::Rejected("native cleanup inventory repeats an identity".into()),
        AdapterError::Unavailable("native cleanup inventory exceeds its bound".into()),
    ] {
        assert_eq!(cursor.advance().await.unwrap_err(), message);
    }
    assert_eq!(cursor.advance().await.unwrap().unwrap(), [expected]);
}

#[test]
fn home_receipt_preserves_native_authority_and_refusal_order() {
    use cma_sandbox_adapter::agent_sandbox::NativePoolHomeOrigin;
    use cma_sandbox_adapter::{HomeVolumeAttachment, HomeVolumeReceipt};

    let (_, plan) = cleanup_fixture(HomeVolumeMode::NativeVctFullHomeV2);
    let request = plan.request.home;
    let mut claim = plan.claim.unwrap();
    claim.sandbox_name = Some("warm-member".into());
    let authority = NativePoolHomeOrigin::new(claim, "member-uid".into(), "retained-pvc".into());
    let attachment = HomeVolumeAttachment {
        receipt: HomeVolumeReceipt {
            native_authority: Some(Box::new(authority.clone())),
            volume_id: "home-one".into(),
            request_sha256: request.computed_sha256(),
            storage_reference: "home-warm-member".into(),
            storage_generation: "retained-pvc".into(),
        },
        request,
    };
    attachment.validate_for("sbx_one").unwrap();
    assert_eq!(
        attachment.validate_for("another-sandbox").unwrap_err(),
        AdapterError::Rejected("home storage belongs to another sandbox".into()),
    );

    let mut changed = attachment.clone();
    changed.receipt.native_authority = None;
    assert_eq!(
        changed.validate_for("another-sandbox").unwrap_err(),
        AdapterError::Rejected("native home authority is missing".into()),
    );
    changed.receipt.request_sha256 = "stale".into();
    assert_eq!(
        changed.identity().unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into()),
    );
    changed.request.policy.capacity_gib = 0;
    assert_eq!(
        changed.identity().unwrap_err(),
        AdapterError::Rejected("home storage policy is invalid".into()),
    );

    let mut changed = attachment.clone();
    changed.receipt.storage_reference = "other-storage".into();
    let wrong_origin =
        AdapterError::Rejected("native home authority does not match its allocation".into());
    assert_eq!(changed.identity().unwrap_err(), wrong_origin);
    let origin = changed.receipt.native_authority.as_mut().unwrap();
    origin.claim.sandbox_name = None;
    assert_eq!(
        changed.identity().unwrap_err(),
        AdapterError::Rejected("native home has no assigned Sandbox".into()),
    );
    let origin = changed.receipt.native_authority.as_mut().unwrap();
    origin.pvc_uid = "replacement-pvc".into();
    assert_eq!(changed.identity().unwrap_err(), wrong_origin);
    let origin = changed.receipt.native_authority.as_mut().unwrap();
    origin.pvc_uid = "retained-pvc".into();
    origin.claim.request.home.sandbox_id = "another-sandbox".into();
    assert_eq!(changed.identity().unwrap_err(), wrong_origin);

    let mut legacy = super::snapshot_request_fixture().home;
    assert_eq!(
        legacy.identity().unwrap(),
        "QxbHfA1dSXTd1EuIbTmFUyJH7Em_VeHwVF6Krhm4A0s",
    );
    legacy.receipt.storage_reference = "é".repeat(128);
    legacy.validate_for("sbx_one").unwrap();
    legacy.receipt.storage_reference.push('a');
    assert_eq!(
        legacy.identity().unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into()),
    );
    legacy.receipt.storage_reference = "disk-one".into();
    legacy.receipt.native_authority = Some(Box::new(authority));
    assert_eq!(
        legacy.identity().unwrap_err(),
        AdapterError::Rejected("legacy home cannot change controller ownership mode".into()),
    );
}
