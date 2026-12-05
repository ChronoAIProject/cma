//! Isolated fake Kubernetes API serving native warm-pool resources, `/exec` assignment, and `/portforward`.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use layer3_adapter::runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::runtime_process::RealRuntimeProcess;

pub(super) const PREFIX: &str = "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test";
pub(super) const MEMBER: &str =
    "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/warm-member";
pub(super) const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-member";
pub(super) const PODS: &str = "/api/v1/namespaces/cma-test/pods";
pub(super) const VOLUME: &str =
    "/api/v1/namespaces/cma-test/persistentvolumeclaims/home-warm-member";

#[derive(Default)]
pub(super) struct ApiState {
    pub rows: BTreeMap<String, Value>,
    pub calls: Vec<(String, String)>,
    pub assignments: Vec<RuntimeBootstrapRequest>,
    pub deletes: AtomicUsize,
    pub enable_foreground_claim_cleanup: bool,
    version: u64,
    runtime: Arc<Mutex<Option<Arc<RealRuntimeProcess>>>>,
}

#[derive(Clone)]
struct EndpointState {
    api: Arc<Mutex<ApiState>>,
    proxy_addr: Option<SocketAddr>,
}

pub(super) struct K8sEndpoint {
    pub address: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for K8sEndpoint {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl K8sEndpoint {
    pub(super) fn kube_client(&self) -> kube::Client {
        let mut config = kube::Config::new(format!("http://{}", self.address).parse().unwrap());
        config.default_retry = false;
        kube::Client::try_from(config).unwrap()
    }
}

pub(super) struct NativePoolApi {
    pub state: Arc<Mutex<ApiState>>,
    pub runtime: Arc<Mutex<Option<Arc<RealRuntimeProcess>>>>,
    base: K8sEndpoint,
}

impl NativePoolApi {
    pub(super) async fn new() -> Self {
        let runtime = Arc::new(Mutex::new(None));
        let state = Arc::new(Mutex::new(ApiState {
            runtime: Arc::clone(&runtime),
            ..ApiState::default()
        }));
        let base = spawn_router(Arc::clone(&state), None).await;
        Self {
            state,
            runtime,
            base,
        }
    }

    pub(super) fn kube_client(&self) -> kube::Client {
        self.base.kube_client()
    }

    pub(super) async fn spawn_endpoint(&self, proxy_addr: SocketAddr) -> K8sEndpoint {
        spawn_router(Arc::clone(&self.state), Some(proxy_addr)).await
    }
}

async fn spawn_router(api: Arc<Mutex<ApiState>>, proxy_addr: Option<SocketAddr>) -> K8sEndpoint {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new()
        .route(&format!("{POD}/exec"), any(assign))
        .route(&format!("{POD}/portforward"), any(portforward))
        .fallback(handle_k8s)
        .with_state(EndpointState { api, proxy_addr });
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    K8sEndpoint { address, task }
}

async fn handle_k8s(State(ep): State<EndpointState>, req: Request<Body>) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
    let body: Value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    let path = parts.uri.path();
    let mut st = ep.api.lock().unwrap();
    st.calls.push((parts.method.to_string(), path.into()));
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","code":404});
    let (code, value) = match parts.method.as_str() {
        "GET" if st.rows.contains_key(path) => (200, st.rows[path].clone()),
        "GET"
            if [
                "pods",
                "sandboxes",
                "sandboxclaims",
                "sandboxwarmpools",
                "sandboxtemplates",
                "persistentvolumeclaims",
            ]
            .iter()
            .any(|r| path.ends_with(&format!("/{r}"))) =>
        {
            let url = url::Url::parse(&format!("http://fixture{}", parts.uri)).unwrap();
            let selector = url
                .query_pairs()
                .find(|(k, _)| k == "labelSelector")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<_> = st
                .rows
                .iter()
                .filter(|(k, row)| {
                    k.starts_with(&format!("{path}/"))
                        && selector.split(',').filter(|s| !s.is_empty()).all(|t| {
                            let (lk, lv) = t.split_once('=').unwrap();
                            row["metadata"]["labels"][lk] == lv
                        })
                })
                .map(|(_, row)| row.clone())
                .collect();
            let (ver, kind) = match path.rsplit('/').next().unwrap() {
                "pods" => ("v1", "PodList"),
                "persistentvolumeclaims" => ("v1", "PersistentVolumeClaimList"),
                "sandboxes" => ("agents.x-k8s.io/v1beta1", "SandboxList"),
                "sandboxclaims" => ("extensions.agents.x-k8s.io/v1beta1", "SandboxClaimList"),
                "sandboxwarmpools" => ("extensions.agents.x-k8s.io/v1beta1", "SandboxWarmPoolList"),
                "sandboxtemplates" => ("extensions.agents.x-k8s.io/v1beta1", "SandboxTemplateList"),
                _ => unreachable!(),
            };
            (
                200,
                json!({"apiVersion":ver,"kind":kind,"metadata":{"resourceVersion":st.version.to_string()},"items":items}),
            )
        }
        "GET" => (404, missing),
        "POST" => {
            let name = body["metadata"]["name"].as_str().unwrap().to_owned();
            let key = format!("{path}/{name}");
            st.version += 1;
            let mut row = body;
            let uid = format!("fixture-{}", st.version);
            row["metadata"]["uid"] = json!(uid);
            row["metadata"]["resourceVersion"] = json!(st.version.to_string());
            row["metadata"]["generation"] = json!(1);
            if path.ends_with("/sandboxwarmpools") {
                row["status"] = json!({"observedGeneration": 1, "replicas": 1, "readyReplicas": 1});
            }
            if path.ends_with("/sandboxclaims") {
                row["status"] = json!({"sandbox": {"name": "warm-member"}});
                let pool_name = row["spec"]["warmPoolRef"]["name"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let tmpl_name = st.rows[&format!("{PREFIX}/sandboxwarmpools/{pool_name}")]["spec"]
                    ["sandboxTemplateRef"]["name"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let claim_uid = row["metadata"]["uid"].as_str().unwrap().to_owned();
                bind_member_from_template(&mut st, &tmpl_name, &name, &claim_uid);
            }
            st.rows.insert(key, row.clone());
            (201, row)
        }
        "PATCH" => {
            let mut row = st.rows[path].clone();
            merge(&mut row, &body);
            st.version += 1;
            row["metadata"]["resourceVersion"] = json!(st.version.to_string());
            if body.get("spec").is_some() {
                let next_gen = row["metadata"]["generation"].as_u64().unwrap() + 1;
                row["metadata"]["generation"] = json!(next_gen);
                if path == MEMBER {
                    row["status"]["conditions"][0]["observedGeneration"] = json!(next_gen);
                }
            }
            st.rows.insert(path.into(), row.clone());
            (200, row)
        }
        "DELETE" if st.enable_foreground_claim_cleanup && path.contains("/sandboxclaims/") => {
            let Some(claim) = st.rows.get(path) else {
                return (StatusCode::NOT_FOUND, Json(missing)).into_response();
            };
            assert_eq!(body["propagationPolicy"], "Foreground");
            assert_eq!(body["preconditions"]["uid"], claim["metadata"]["uid"]);
            assert_eq!(
                body["preconditions"]["resourceVersion"],
                claim["metadata"]["resourceVersion"]
            );
            let name = claim["metadata"]["name"].as_str().unwrap();
            let member = &st.rows[MEMBER];
            assert_eq!(member["metadata"]["ownerReferences"][0]["name"], name);
            assert_eq!(
                member["metadata"]["ownerReferences"][0]["uid"],
                claim["metadata"]["uid"]
            );
            for path in [path, MEMBER, POD, VOLUME] {
                assert!(st.rows.remove(path).is_some());
            }
            st.deletes.fetch_add(1, Ordering::SeqCst);
            (
                200,
                json!({"apiVersion":"v1","kind":"Status","status":"Success","code":200}),
            )
        }
        "DELETE" => {
            st.deletes.fetch_add(1, Ordering::SeqCst);
            (
                403,
                json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"Forbidden","code":403}),
            )
        }
        _ => panic!("unexpected K8s method {}", parts.method),
    };
    (StatusCode::from_u16(code).unwrap(), Json(value)).into_response()
}

fn bind_member_from_template(
    st: &mut ApiState,
    tmpl_name: &str,
    claim_name: &str,
    claim_uid: &str,
) {
    let mut blueprint = st.rows[&format!("{PREFIX}/sandboxtemplates/{tmpl_name}")]["spec"].clone();
    for field in [
        "volumeClaimTemplatesPolicy",
        "networkPolicyManagement",
        "networkPolicy",
    ] {
        blueprint.as_object_mut().unwrap().remove(field);
    }
    blueprint["podTemplate"]["metadata"]["labels"]["agents.x-k8s.io/sandbox-template-ref-hash"] =
        json!(name_hash(tmpl_name));
    blueprint["operatingMode"] = json!("Running");
    let mut volume = blueprint["volumeClaimTemplates"][0].clone();
    volume["apiVersion"] = json!("v1");
    volume["kind"] = json!("PersistentVolumeClaim");
    volume["metadata"]["name"] = json!("home-warm-member");
    volume["metadata"]["namespace"] = json!("cma-test");
    volume["metadata"]["uid"] = json!("pvc-uid");
    volume["metadata"]["resourceVersion"] = json!("51");
    volume["metadata"]["ownerReferences"] = json!([{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true,"blockOwnerDeletion":true}]);
    st.rows.insert(VOLUME.into(), volume);
    st.rows.insert(MEMBER.into(), json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"warm-member","namespace":"cma-test","uid":"member-uid","resourceVersion":"50","generation":1,
            "ownerReferences":[{"apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim","name":claim_name,"uid":claim_uid,"controller":true,"blockOwnerDeletion":true}]},
        "spec":blueprint,"status":{"conditions":[{"type":"Ready","status":"True","observedGeneration":1}]}
    }));
    st.rows.insert(POD.into(), json!({
        "apiVersion":"v1","kind":"Pod",
        "metadata":{"name":"warm-member","namespace":"cma-test","uid":"original-pod",
            "labels":{"cma/control-plane":"test","agents.x-k8s.io/sandbox-name-hash":name_hash("warm-member")},
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]},
        "status":{"phase":"Running","podIP":"10.0.0.7","conditions":[{"type":"Ready","status":"True"}],
            "containerStatuses":[{"name":"runtime","image":"runtime","imageID":"image-id","containerID":"containerd://original","ready":true,"restartCount":0,"state":{"running":{}}}]}
    }));
}

async fn assign(State(ep): State<EndpointState>, ws: WebSocketUpgrade) -> Response {
    let state = ep.api;
    ws.protocols(["v5.channel.k8s.io"])
        .on_upgrade(move |mut socket| async move {
            let mut input = Vec::new();
            while let Some(msg) = socket.recv().await {
                let Message::Binary(bytes) = msg.unwrap() else {
                    continue;
                };
                if bytes.as_ref() == [255, 0] {
                    break;
                }
                assert_eq!(bytes[0], 0);
                input.extend_from_slice(&bytes[1..]);
            }
            let request: RuntimeBootstrapRequest = serde_json::from_slice(&input).unwrap();
            let runtime_slot = Arc::clone(&state.lock().unwrap().runtime);
            let needs_spawn = runtime_slot.lock().unwrap().is_none();
            if needs_spawn {
                let spawned = Arc::new(RealRuntimeProcess::start(&request.environment).await);
                *runtime_slot.lock().unwrap() = Some(spawned);
            }
            let receipt = RuntimeBootstrapReceipt::for_request(&request).unwrap();
            state.lock().unwrap().assignments.push(request);
            let mut stdout = vec![1];
            stdout.extend(serde_json::to_vec(&receipt).unwrap());
            socket.send(Message::Binary(stdout.into())).await.unwrap();
            let mut status = vec![3];
            status.extend(
                serde_json::to_vec(&json!({"apiVersion":"v1","kind":"Status","status":"Success"}))
                    .unwrap(),
            );
            let _ = socket.send(Message::Binary(status.into())).await;
            let _ = socket.send(Message::Close(None)).await;
        })
        .into_response()
}

async fn portforward(State(ep): State<EndpointState>, ws: WebSocketUpgrade) -> Response {
    let proxy_addr = ep
        .proxy_addr
        .expect("portforward called on base API endpoint without supervisor proxy");
    ws.protocols(["v5.channel.k8s.io"])
        .on_upgrade(move |mut socket| async move {
            for channel in [0u8, 1u8] {
                let mut frame = vec![channel];
                frame.extend(9090u16.to_le_bytes());
                if socket.send(Message::Binary(frame.into())).await.is_err() {
                    return;
                }
            }
            let Ok(stream) = tokio::net::TcpStream::connect(proxy_addr).await else {
                let _ = socket.send(Message::Close(None)).await;
                return;
            };
            let (mut reader, mut writer) = stream.into_split();
            let mut buf = vec![0u8; 8192];
            let mut client_closed = false;
            loop {
                tokio::select! {
                    incoming = socket.recv(), if !client_closed => {
                        match incoming {
                            Some(Ok(Message::Binary(bytes))) => {
                                if bytes.is_empty() || bytes[0] == 255 {
                                    client_closed = true;
                                    let _ = writer.shutdown().await;
                                    continue;
                                }
                                if bytes[0] == 0 && writer.write_all(&bytes[1..]).await.is_err() {
                                    return;
                                }
                            }
                            Some(Ok(Message::Ping(bytes))) => {
                                if socket.send(Message::Pong(bytes)).await.is_err() {
                                    return;
                                }
                            }
                            _ => return,
                        }
                    }
                    read = reader.read(&mut buf) => {
                        let Ok(n) = read else {
                            return;
                        };
                        if n == 0 {
                            let _ = socket.send(Message::Close(None)).await;
                            return;
                        }
                        let mut out = Vec::with_capacity(1 + n);
                        out.push(0);
                        out.extend_from_slice(&buf[..n]);
                        if socket.send(Message::Binary(out.into())).await.is_err() {
                            return;
                        }
                    }
                }
            }
        })
        .into_response()
}

fn merge(target: &mut Value, patch: &Value) {
    if let Some(fields) = patch.as_object() {
        if !target.is_object() {
            *target = json!({});
        }
        for (k, v) in fields {
            if v.is_null() {
                target.as_object_mut().unwrap().remove(k);
            } else {
                merge(&mut target[k], v);
            }
        }
    } else {
        *target = patch.clone();
    }
}

fn name_hash(name: &str) -> String {
    let hash = name.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    format!("{hash:08x}")
}
