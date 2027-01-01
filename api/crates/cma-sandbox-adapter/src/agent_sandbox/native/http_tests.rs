//! Exercise real kube-rs HTTP requests, including response loss and UID fencing.
use super::*;
use crate::{HomeVolumePolicy, HomeVolumeRequest};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "pod_read_tests.rs"]
mod pod_read_tests;

#[path = "observation_tests.rs"]
mod observation_tests;

#[path = "startup_provision_tests.rs"]
mod startup_provision_tests;

struct Fixture {
    client: AgentSandboxClient,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    async fn start(replies: Vec<(u16, Value)>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let task = tokio::spawn(async move {
            for (status, body) in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let (header_end, length) = loop {
                    let mut buf = [0; 8192];
                    let count = socket.read(&mut buf).await.unwrap();
                    assert_ne!(count, 0);
                    bytes.extend_from_slice(&buf[..count]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..end]);
                        let length = headers
                            .lines()
                            .find_map(|s| {
                                s.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        break (end + 4, length);
                    }
                };
                while bytes.len() < header_end + length {
                    let mut buf = [0; 8192];
                    let count = socket.read(&mut buf).await.unwrap();
                    assert_ne!(count, 0);
                    bytes.extend_from_slice(&buf[..count]);
                }
                let line = String::from_utf8_lossy(&bytes[..header_end])
                    .lines()
                    .next()
                    .unwrap()
                    .to_owned();
                let request = if length == 0 {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap()
                };
                observed.lock().unwrap().push((line, request));
                if status == 0 {
                    continue;
                } // successful create, lost response
                let body = body.to_string();
                socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let client = AgentSandboxClient::new(
            kube::Client::try_from(kube::Config::new(
                format!("http://{address}").parse().unwrap(),
            ))
            .unwrap(),
            super::tests::config(),
            "fixture",
        )
        .unwrap();
        Self {
            client,
            calls,
            task,
        }
    }

    fn start_routed(
        pvcs: Vec<(u16, Value)>,
        sandboxes: Vec<(u16, Value)>,
        pods: Vec<(u16, Value)>,
    ) -> Self {
        use http_body_util::BodyExt;
        use std::collections::VecDeque;
        let pvcs = Arc::new(Mutex::new(VecDeque::from(pvcs)));
        let sandboxes = Arc::new(Mutex::new(VecDeque::from(sandboxes)));
        let pods = Arc::new(Mutex::new(VecDeque::from(pods)));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
            let line = format!("{} {}", request.method(), request.uri());
            let path = request.uri().path().to_owned();
            let queue = if path.contains("/persistentvolumeclaims/") {
                pvcs.clone()
            } else if path.contains("/pods/") {
                pods.clone()
            } else {
                sandboxes.clone()
            };
            let observed = observed.clone();
            async move {
                let bytes = request.into_body().collect().await.unwrap().to_bytes();
                let payload = if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                };
                observed.lock().unwrap().push((line, payload));
                let (status, body) = queue
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| panic!("unexpected request to {path}"));
                Ok::<_, std::convert::Infallible>(
                    http::Response::builder()
                        .status(status)
                        .header(http::header::CONTENT_TYPE, "application/json")
                        .body(kube::client::Body::from(serde_json::to_vec(&body).unwrap()))
                        .unwrap(),
                )
            }
        });
        let client = AgentSandboxClient::new(
            kube::Client::new(service, "cma-test"),
            super::tests::config(),
            "fixture",
        )
        .unwrap();
        Self {
            client,
            calls,
            task: tokio::spawn(async {}),
        }
    }
}
fn object() -> (crate::provider_model::ProviderSandboxRequest, Value) {
    let mut request = super::tests::request();
    request.volumes.clear();
    let config = super::tests::config();
    // Derive the same control token as the client without creating network IO.
    let client = AgentSandboxClient::new(
        kube::Client::try_from(kube::Config::new("http://127.0.0.1:1".parse().unwrap())).unwrap(),
        config.clone(),
        "fixture",
    )
    .unwrap();
    let name = model::name(&request).unwrap();
    let desired = model::desired(&config, &request, &client.control_token(&name)).unwrap();
    let mut object = serde_json::to_value(desired).unwrap();
    object["metadata"]["uid"] = json!("sandbox-uid");
    object["metadata"]["resourceVersion"] = json!("7");
    object["metadata"]["generation"] = json!(1);
    (request, object)
}
fn missing() -> Value {
    json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","code":404,"message":"absent"})
}

#[tokio::test]
async fn preflight_uses_only_original_discovery_routes() {
    let version = json!({
        "major": "1", "minor": "35", "gitVersion": "v1.35.0", "gitCommit": "fixture",
        "gitTreeState": "clean", "buildDate": "2026-12-31T00:00:00Z", "goVersion": "fixture",
        "compiler": "fixture", "platform": "linux/arm64"
    });
    let catalog = |group: &str, names: &[&str]| json!({
        "apiVersion": "v1", "kind": "APIResourceList", "groupVersion": group,
        "resources": names.iter().map(|name| json!({
            "name": name, "singularName": "", "namespaced": true, "kind": "Fixture", "verbs": []
        })).collect::<Vec<_>>()
    });
    let agents = "agents.x-k8s.io/v1beta1";
    let pools = "extensions.agents.x-k8s.io/v1beta1";
    let fixture = Fixture::start(vec![
        (200, version.clone()),
        (200, catalog(agents, &["sandboxes"])),
        (200, catalog(pools, &["sandboxwarmpools", "sandboxclaims"])),
    ]).await;
    fixture.client.preflight().await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls[0].0.starts_with("GET /version "));
    assert!(calls[1].0.starts_with(&format!("GET /apis/{agents} ")));
    assert!(calls[2].0.starts_with(&format!("GET /apis/{pools} ")));
    drop(calls);

    let fixture = Fixture::start(vec![(200, version), (200, catalog(agents, &[]))]).await;
    assert!(matches!(
        fixture.client.preflight().await,
        Err(AdapterError::Unavailable(detail))
            if detail == "agents.x-k8s.io/v1beta1 sandboxes CRD missing"
    ));
    assert_eq!(fixture.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn receipted_native_create_and_delete_keep_the_original_incarnation() {
    let (request, original) = object();
    let digest = "a".repeat(64);
    let success = json!({"apiVersion":"v1","kind":"Status","status":"Success"});
    let mut replacement = original.clone();
    replacement["metadata"]["uid"] = json!("other-uid");
    let fixture = Fixture::start(vec![
        (404, missing()),
        (201, original.clone()),
        (200, replacement),
        (200, original),
        (200, success),
        (404, missing()),
        (404, missing()),
    ]).await;
    let provision = fixture.client.create_receipted(&request, "create-operation", &digest)
        .await.unwrap();
    assert_eq!(provision.operation_id(), "create-operation");
    assert_eq!(provision.request_sha256(), digest);
    assert_eq!(provision.incarnation().uid(), "sandbox-uid");
    assert_eq!(provision.pre_dispatch_list_version(), "absent-get");
    assert!(fixture.client.finalize(&provision, "delete-operation").await.is_err());
    assert_eq!(fixture.calls.lock().unwrap().len(), 3);
    let finality = fixture.client.finalize(&provision, "delete-operation").await.unwrap();
    assert_eq!(finality.original(), &provision);
    assert_eq!(finality.delete_resource_version(), "7");
    assert_eq!(finality.delete_operation_id(), "delete-operation");
    assert_eq!(finality.absent_runtime_list_version(), "absent-get");
    assert_eq!(finality.absent_owned_pods_list_version(), "absent-get");
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 7);
    assert!(calls[1].0.starts_with("POST "));
    assert!(calls[4].0.starts_with("DELETE "));
    assert_eq!(calls[4].1["preconditions"], json!({"uid":"sandbox-uid","resourceVersion":"7"}));
    assert_eq!(calls[4].1["propagationPolicy"], "Foreground");
}

#[tokio::test]
async fn retirement_loopback_uses_the_captured_pod_and_preserves_a_provider_refusal() {
    let fixture = Fixture::start(vec![(403, json!({
        "apiVersion": "v1", "kind": "Status", "status": "Failure",
        "reason": "Forbidden", "code": 403, "message": "synthetic exec refusal"
    }))]).await;
    let captured = PodBinding {
        sandbox_name: "member".into(),
        sandbox_uid: "member-uid".into(),
        pod_name: "captured".into(),
        pod_uid: "captured-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_container_id: None,
        runtime_restart_count: None,
        runtime_generation: Some(2),
    };
    assert!(fixture.client.retirement_loopback_unavailable(&captured).await.is_err());
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].0.contains("/pods/captured/exec?"));
    assert!(calls[0].0.contains("container=runtime"));
}

#[tokio::test]
async fn lost_create_response_recovers_same_uid_and_changed_spec_is_refused() {
    let (request, object) = object();
    let fixture = Fixture::start(vec![
        (404, missing()),
        (0, Value::Null),
        (200, object.clone()),
        (200, object),
    ])
    .await;
    let handle = fixture.client.create(&request).await.unwrap();
    assert!(handle.0.ends_with(":sandbox-uid"));
    let mut changed = request;
    changed.resource_limits.insert("cpu".into(), "1000m".into());
    assert!(fixture.client.create(&changed).await.is_err());
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(line, _)| line.starts_with("POST "))
            .count(),
        1
    );
    assert!(calls[1]
        .0
        .contains("/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes"));
}

#[tokio::test]
async fn suspend_and_delete_send_exact_uid_version_and_foreground_policy() {
    let (_, object) = object();
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let handle = RuntimeHandle(format!("agent-sandbox:{name}:sandbox-uid"));
    let mut suspended = object.clone();
    suspended["spec"]["operatingMode"] = json!("Suspended");
    suspended["metadata"]["resourceVersion"] = json!("8");
    let fixture = Fixture::start(vec![
        (200, object),
        (200, suspended.clone()),
        (200, suspended.clone()),
        (200, suspended),
        (404, missing()),
        (404, missing()),
    ])
    .await;
    fixture.client.set_suspended(&handle, true).await.unwrap();
    fixture.client.delete(&handle).await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert!(calls[1].0.starts_with("PATCH "));
    assert_eq!(
        calls[1].1["metadata"],
        json!({"uid":"sandbox-uid","resourceVersion":"7"})
    );
    assert_eq!(calls[1].1["spec"]["operatingMode"], "Suspended");
    assert!(calls[3].0.starts_with("DELETE "));
    assert_eq!(
        calls[3].1["preconditions"],
        json!({"uid":"sandbox-uid","resourceVersion":"8"})
    );
    assert_eq!(calls[3].1["propagationPolicy"], "Foreground");
    assert!(calls[4].0.contains(&format!("/sandboxes/{name}")));
    assert!(!calls[4].0.contains("fieldSelector="));
    assert!(!calls[4].0.contains("labelSelector="));
    assert!(calls[5]
        .0
        .contains(&format!("/namespaces/cma-test/pods/{name}")));
    assert!(!calls[5].0.contains("labelSelector="));
}

#[tokio::test]
async fn deletion_retry_waits_for_the_original_pod_even_after_the_crd_is_gone() {
    let (_, object) = object();
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let handle = RuntimeHandle(format!("agent-sandbox:{name}:sandbox-uid"));
    let lingering = json!({"apiVersion":"v1","kind":"Pod","metadata":{
        "name":name,"namespace":"cma-test","uid":"pod-uid",
        "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
            "name":name,"uid":"sandbox-uid","controller":true}]}});
    let fixture = Fixture::start(vec![
        (404, missing()),
        (404, missing()),
        (404, missing()),
        (200, lingering),
        (404, missing()),
        (404, missing()),
    ])
    .await;
    fixture.client.delete(&handle).await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(
        calls.len(),
        6,
        "must observe the Pod disappearing before success"
    );
    assert!(calls.iter().all(|(line, _)| line.starts_with("GET ")));
    assert!(calls[3].0.contains(&format!("/pods/{name}")));
    assert!(calls[5].0.contains(&format!("/pods/{name}")));
    assert!(!calls[3].0.contains("labelSelector="));
    assert!(!calls[5].0.contains("labelSelector="));
}

#[tokio::test]
async fn absent_crd_cannot_complete_deletion_with_a_failed_pod_read() {
    let (_, object) = object();
    let handle = RuntimeHandle(format!(
        "agent-sandbox:{}:sandbox-uid",
        object["metadata"]["name"].as_str().unwrap()
    ));
    let failed = json!({"apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":"InternalError","code":500,"message":"synthetic pod read failure"});
    let fixture = Fixture::start(vec![
        (404, missing()),
        (404, missing()),
        (404, missing()),
        (500, failed),
    ])
    .await;
    assert!(matches!(
        fixture.client.delete(&handle).await,
        Err(AdapterError::Unavailable(_))
    ));
}

#[tokio::test]
async fn warm_member_pod_discovery_requires_tracking_label_and_exact_owner_without_runtime_label() {
    let (_, mut object) = object();
    object["status"]["conditions"] =
        json!([{"type":"Ready","status":"True","observedGeneration":1}]);
    let name = object["metadata"]["name"].as_str().unwrap();
    let handle = RuntimeHandle(format!("agent-sandbox:{name}:sandbox-uid"));
    for case in [
        "warm",
        "foreign_uid",
        "foreign_hash",
        "foreign_owner",
        "absent",
    ] {
        let mut pod = json!({"apiVersion":"v1","kind":"Pod", "metadata":{
            "name":name,"namespace":"cma-test","uid":"warm-pod",
            "labels":{OWNER_LABEL:"cma-test",pods::TRACKING_LABEL:pods::name_hash(name)},
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":name,"uid":"sandbox-uid","controller":true}]},
            "status":{"phase":"Running","podIP":"10.0.0.7","conditions":[{"type":"Ready","status":"True"}]}});
        match case {
            "foreign_uid" => pod["metadata"]["ownerReferences"][0]["uid"] = json!("replacement"),
            "foreign_hash" => pod["metadata"]["labels"][pods::TRACKING_LABEL] = json!("00000000"),
            "foreign_owner" => pod["metadata"]["labels"][OWNER_LABEL] = json!("other-team"),
            _ => (),
        }
        let pod_reply = if case == "absent" {
            (404, missing())
        } else {
            (200, pod)
        };
        let fixture = pod_read_tests::Reads::new((200, object.clone()), pod_reply);
        let result = fixture.client.pod_binding(&handle).await;
        assert_eq!(result.is_ok(), case == "warm", "{case}");
        if let Ok(binding) = result {
            assert_eq!(binding.pod_uid, "warm-pod");
            assert_eq!(binding.sandbox_uid, "sandbox-uid");
        }
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        let pod_uri = calls
            .iter()
            .find(|uri| uri.path().contains("/pods/"))
            .unwrap();
        assert_eq!(
            pod_uri.path(),
            format!("/api/v1/namespaces/cma-test/pods/{name}")
        );
        assert!(pod_uri.query().is_none());
    }
}

#[tokio::test]
async fn deletion_observes_original_crd_uid_even_when_its_management_label_changes() {
    let (_, mut object) = object();
    let name = object["metadata"]["name"].as_str().unwrap().to_owned();
    let handle = RuntimeHandle(format!("agent-sandbox:{name}:sandbox-uid"));
    object["metadata"]["labels"][OWNER_LABEL] = json!("changed");
    let fixture = Fixture::start(vec![
        (404, missing()),
        (404, missing()),
        (200, object),
        (404, missing()),
        (404, missing()),
    ])
    .await;
    fixture.client.delete(&handle).await.unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 5);
    for (call, _) in &calls[2..4] {
        assert!(!call.contains("labelSelector="));
        assert!(!call.contains("fieldSelector="));
        assert!(call.contains(&format!("/sandboxes/{name}")));
    }
    assert!(calls[4].0.contains(&format!("/pods/{name}")));
    assert!(calls.iter().all(|(line, _)| line.starts_with("GET ")));
}

#[tokio::test]
async fn foreign_home_claim_is_refused_before_creating_sandbox() {
    let request = super::tests::request();
    let allocation = HomeVolumeRequest {
        scope: None,
        volume_id: "home-one".into(),
        sandbox_id: "someone-elses-sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "standard".into(),
            capacity_gib: 10,
            template_name: "seed".into(),
            template_generation: "one".into(),
        },
    };
    let claim = json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{"name":"cma-home-test","namespace":"cma-test","labels":{"cma/home-managed-by":"cma-test"},"annotations":{"cma/home-allocation":serde_json::to_string(&allocation).unwrap(),"cma/home-request-sha256":allocation.computed_sha256()}}});
    let fixture = Fixture::start(vec![(200, claim)]).await;
    assert!(fixture.client.create(&request).await.is_err());
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0]
        .0
        .starts_with("GET /api/v1/namespaces/cma-test/persistentvolumeclaims/cma-home-test"));
}

#[tokio::test]
async fn stale_ready_condition_cannot_bind_a_pod() {
    let (_, mut object) = object();
    object["status"]["conditions"] =
        json!([{"type":"Ready","status":"True","observedGeneration":1}]);
    object["metadata"]["generation"] = json!(2);
    let handle = RuntimeHandle(format!(
        "agent-sandbox:{}:sandbox-uid",
        object["metadata"]["name"].as_str().unwrap()
    ));
    let fixture = pod_read_tests::Reads::new((200, object), (404, missing()));
    assert!(fixture.client.pod_binding(&handle).await.is_err());
    assert_eq!(fixture.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn pvc_mount_requires_the_exact_admitted_uid_even_with_identical_labels() {
    let mut request = super::tests::request();
    let allocation = HomeVolumeRequest {
        scope: None,
        volume_id: "home-one".into(),
        sandbox_id: "logical-sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "standard".into(),
            capacity_gib: 10,
            template_name: "seed".into(),
            template_generation: "one".into(),
        },
    };
    let attachment = crate::HomeVolumeAttachment {
        receipt: crate::HomeVolumeReceipt {
            native_authority: None,
            volume_id: allocation.volume_id.clone(),
            request_sha256: allocation.computed_sha256(),
            storage_reference: "cma-home-test".into(),
            storage_generation: "original-pvc-uid".into(),
        },
        request: allocation.clone(),
    };
    request
        .metadata
        .insert("cma/home-identity".into(), attachment.identity().unwrap());
    let claim = json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{
        "name":"cma-home-test","namespace":"cma-test","uid":"replacement-pvc-uid",
        "labels":{"cma/home-managed-by":"cma-test"},"annotations":{
            "cma/home-allocation":serde_json::to_string(&allocation).unwrap(),"cma/home-request-sha256":allocation.computed_sha256()}}});
    let fixture = Fixture::start(vec![(200, claim)]).await;
    assert!(fixture.client.create(&request).await.is_err());
    assert_eq!(fixture.calls.lock().unwrap().len(), 1);
}

#[path = "suspension_http_tests.rs"]
mod suspension;

#[path = "paused_receiver_tests.rs"]
mod paused_receiver_tests;

#[path = "funding_http_tests.rs"]
mod funding_http_tests;
