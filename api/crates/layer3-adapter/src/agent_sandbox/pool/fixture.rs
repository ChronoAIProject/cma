use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{read_fixture::not_found, *};

#[path = "fixture_connection_tests.rs"]
mod connection_tests;

#[path = "fixture_helpers.rs"]
mod helpers;

const HEADER_LIMIT: usize = 128 * 1024;

#[derive(Default)]
pub(super) struct State {
    pub rows: BTreeMap<String, Value>,
    pub calls: Vec<(String, Value)>,
    pub lose: Vec<String>,
    pub timeout_after_write: Vec<String>,
    pub conflict: Vec<String>,
    pub concurrent_patch_status: BTreeMap<String, Value>,
    pub precondition_failed: Vec<String>,
    pub list_replies: VecDeque<(u16, Value)>,
    pub read_replies: VecDeque<(String, u16, Value)>,
    /// Scripted replies to writes, by `METHOD path`, each used once.
    pub write_replies: VecDeque<(String, u16, Value)>,
    pub list_queries: Vec<String>,
    pub assignments: Vec<crate::runtime_bootstrap::RuntimeBootstrapRequest>,
    pub fail_exec: bool,
    pub inspection_output: Option<Value>,
    pub inspections: usize,
    pub exec_mutations: Vec<(String, String, Value)>,
    pub native_annotation_generation: bool,
    pub relay_outcomes: VecDeque<super::fixture_exec::RelayOutcome>,
    pub relay_opens: usize,
    pub relay_requests: usize,
    pub relay_first_marker: Option<tokio::time::Instant>,
    pub response_gates: VecDeque<ResponseGate>,
    pub watch: super::fixture_watch::WatchHub,
    version: u64,
}

impl State {
    pub(super) fn version_string(&self) -> String {
        self.version.to_string()
    }
}

#[derive(Clone)]
pub(super) struct ResponseGate {
    pub call: String,
    pub after_call: Option<String>,
    pub entered: Arc<tokio::sync::Notify>,
    pub release: Arc<tokio::sync::Notify>,
    pub disconnect: Arc<std::sync::atomic::AtomicBool>,
}

pub(super) struct Fixture {
    pub client: AgentSandboxPools,
    pub kubernetes: kube::Client,
    pub state: Arc<Mutex<State>>,
    address: std::net::SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    pub async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        state.lock().unwrap().rows.insert(seed_path().into(),json!({
            "apiVersion":"snapshot.storage.k8s.io/v1","kind":"VolumeSnapshot",
            "metadata":{"name":"seed","namespace":"cma-test","uid":"seed-uid","annotations":{"cma/home-seed-format":"1"}},
            "status":{"readyToUse":true}
        }));
        let owned = state.clone();
        let task = tokio::spawn(async move {
            'connections: loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut input = Vec::new();
                let mut buffer = [0; 8192];
                let end = loop {
                    let remaining = HEADER_LIMIT - input.len();
                    assert!(remaining > 0, "fixture request header exceeded its limit");
                    let take = remaining.min(buffer.len());
                    let count = socket.read(&mut buffer[..take]).await.unwrap();
                    if count == 0 {
                        continue 'connections;
                    }
                    input.extend_from_slice(&buffer[..count]);
                    if let Some(end) = input.windows(4).position(|v| v == b"\r\n\r\n") {
                        break end;
                    }
                };
                let head = String::from_utf8_lossy(&input[..end]);
                if head.lines().next().unwrap().contains("/exec?") {
                    let relay = head.lines().next().unwrap().contains("command=-u");
                    let (reader, writer) = socket.into_split();
                    let reader = std::io::Cursor::new(input).chain(reader);
                    let socket = tokio::io::join(reader, writer);
                    if relay {
                        let state = owned.clone();
                        tokio::spawn(async move {
                            super::fixture_exec::serve_relay(socket, &state).await
                        });
                    } else {
                        super::fixture_exec::serve(socket, &owned).await;
                    }
                    continue;
                }
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                let end = end + 4;
                while input.len() < end + length {
                    let count = socket.read(&mut buffer).await.unwrap();
                    if count == 0 {
                        continue 'connections;
                    }
                    input.extend_from_slice(&buffer[..count]);
                }
                let head = String::from_utf8_lossy(&input[..end]);
                let mut line = head.lines().next().unwrap().split_whitespace();
                let method = line.next().unwrap();
                let path = line.next().unwrap();
                if method == "GET" && path.contains("watch=true") {
                    let state = owned.clone();
                    let req_path = path.to_owned();
                    tokio::spawn(async move {
                        super::fixture_watch::serve_watch(socket, state, req_path).await;
                    });
                    continue;
                }
                let body = if length == 0 {
                    Value::Null
                } else {
                    serde_json::from_slice(&input[end..end + length]).unwrap()
                };
                let (status, body, lose) = respond(&owned, method, path, body);
                if lose {
                    continue;
                }
                let gate = {
                    let mut state = owned.lock().unwrap();
                    if state.response_gates.front().is_some_and(|gate| {
                        gate.call == format!("{method} {}", path.split('?').next().unwrap())
                            && gate.after_call.as_ref().is_none_or(|after| {
                                state.calls.iter().any(|(call, _)| call == after)
                            })
                    }) {
                        state.response_gates.pop_front()
                    } else {
                        None
                    }
                };
                if let Some(gate) = &gate {
                    gate.entered.notify_one();
                    gate.release.notified().await;
                    if gate.disconnect.load(std::sync::atomic::Ordering::SeqCst) {
                        continue;
                    }
                }
                let bytes = body.to_string();
                let written = socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",bytes.len()).as_bytes()).await;
                if let Err(error) = written {
                    assert!(
                        gate.is_some()
                            && matches!(
                                error.kind(),
                                std::io::ErrorKind::BrokenPipe
                                    | std::io::ErrorKind::ConnectionReset
                            ),
                        "unexpected fixture response error: {error}"
                    );
                }
            }
        });
        let config = kube::Config::new(format!("http://{address}").parse().unwrap());
        let kubernetes = super::super::connection::standard_client(config).unwrap();
        let client = AgentSandboxPools::new(kubernetes.clone(), super::super::tests::config());
        Self {
            client,
            kubernetes,
            state,
            address,
            task,
        }
    }
}

pub(super) fn respond(
    state: &Mutex<State>,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value, bool) {
    let mut state = state.lock().unwrap();
    let url = reqwest::Url::parse(&format!("http://fixture{path}")).unwrap();
    let path = url.path();
    state.calls.push((format!("{method} {path}"), body.clone()));
    let call = format!("{method} {path}");
    if method == "GET"
        && state
            .read_replies
            .front()
            .is_some_and(|(expected, _, _)| expected == path)
    {
        let (_, status, body) = state.read_replies.pop_front().unwrap();
        return (status, body, false);
    }
    let scripted = state
        .write_replies
        .iter()
        .position(|(on, _, _)| *on == call);
    if let Some((_, status, body)) = scripted.and_then(|at| state.write_replies.remove(at)) {
        return (status, body, false);
    }
    let lost = state
        .lose
        .iter()
        .position(|pattern| call.starts_with(pattern));
    if let Some(index) = lost {
        state.lose.remove(index);
    }
    let success = json!({"apiVersion":"v1","kind":"Status","status":"Success"});
    let conflict = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"Conflict","message":"conflict","code":409});
    let (status, result) = match method {
        "GET" if path == "/version" => (
            200,
            json!({
                "major": "1",
                "minor": "31",
                "gitVersion": "v1.31.0-fixture",
                "gitCommit": "fixture",
                "gitTreeState": "clean",
                "buildDate": "2026-01-01T00:00:00Z",
                "goVersion": "go1.23.0",
                "compiler": "gc",
                "platform": "linux/amd64"
            }),
        ),
        "GET" if path == "/apis/agents.x-k8s.io/v1beta1" => (
            200,
            json!({
                "kind": "APIResourceList",
                "apiVersion": "v1",
                "groupVersion": "agents.x-k8s.io/v1beta1",
                "resources": [{
                    "name": "sandboxes",
                    "singularName": "sandbox",
                    "namespaced": true,
                    "kind": "Sandbox",
                    "verbs": ["get", "create", "patch", "delete"]
                }]
            }),
        ),
        "GET" if path == "/apis/extensions.agents.x-k8s.io/v1beta1" => (
            200,
            json!({
                "kind": "APIResourceList",
                "apiVersion": "v1",
                "groupVersion": "extensions.agents.x-k8s.io/v1beta1",
                "resources": [
                    {
                        "name": "sandboxclaims",
                        "singularName": "sandboxclaim",
                        "namespaced": true,
                        "kind": "SandboxClaim",
                        "verbs": ["get", "create", "patch", "delete", "watch"]
                    },
                    {
                        "name": "sandboxwarmpools",
                        "singularName": "sandboxwarmpool",
                        "namespaced": true,
                        "kind": "SandboxWarmPool",
                        "verbs": ["get", "list", "watch", "create", "patch", "delete"]
                    },
                    {
                        "name": "sandboxtemplates",
                        "singularName": "sandboxtemplate",
                        "namespaced": true,
                        "kind": "SandboxTemplate",
                        "verbs": ["get", "list", "watch", "create", "patch", "delete"]
                    }
                ]
            }),
        ),
        "GET"
            if path == format!("{}/sandboxwarmpools", prefix())
                || path == format!("{}/sandboxclaims", prefix())
                || path == format!("{}/sandboxtemplates", prefix()) =>
        {
            state
                .list_queries
                .push(url.query().unwrap_or_default().into());
            if let Some((status, body)) = state.list_replies.pop_front() {
                return (status, body, lost.is_some());
            }
            let selector = url
                .query_pairs()
                .find(|(k, _)| k == "labelSelector")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<_> = state
                .rows
                .iter()
                .filter(|(key, value)| {
                    key.starts_with(&format!("{path}/"))
                        && selector
                            .split(',')
                            .filter(|term| !term.is_empty())
                            .all(|term| {
                                let (key, expected) = term.split_once('=').unwrap();
                                value["metadata"]["labels"][key] == expected
                            })
                })
                .map(|(_, v)| v.clone())
                .collect();
            (
                200,
                json!({"apiVersion":API_VERSION,"kind":match path.rsplit('/').next() { Some("sandboxclaims") => "SandboxClaimList", Some("sandboxtemplates") => "SandboxTemplateList", _ => "SandboxWarmPoolList" },
                "metadata":{"resourceVersion":state.version.to_string()},"items":items}),
            )
        }
        "GET" if path == "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes" => {
            let selector = url
                .query_pairs()
                .find(|(k, _)| k == "fieldSelector")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<_> = state
                .rows
                .iter()
                .filter(|(key, value)| {
                    key.starts_with(&format!("{path}/"))
                        && selector
                            .strip_prefix("metadata.name=")
                            .is_none_or(|name| value["metadata"]["name"] == name)
                })
                .map(|(_, v)| v.clone())
                .collect();
            (
                200,
                json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"SandboxList","metadata":{"resourceVersion":state.version.to_string()},"items":items}),
            )
        }
        "GET" if path == "/api/v1/namespaces/cma-test/pods" => {
            let selector = url
                .query_pairs()
                .find(|(k, _)| k == "labelSelector")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<_> = state
                .rows
                .iter()
                .filter(|(key, value)| {
                    key.starts_with(&format!("{path}/"))
                        && selector
                            .split(',')
                            .filter(|term| !term.is_empty())
                            .all(|term| {
                                let (key, expected) = term.split_once('=').unwrap();
                                value["metadata"]["labels"][key] == expected
                            })
                })
                .map(|(_, v)| v.clone())
                .collect();
            (
                200,
                json!({"apiVersion":"v1","kind":"PodList","metadata":{"resourceVersion":state.version.to_string()},"items":items}),
            )
        }
        "GET" if path == "/api/v1/namespaces/cma-test/persistentvolumeclaims" => {
            state
                .list_queries
                .push(url.query().unwrap_or_default().into());
            if let Some((status, body)) = state.list_replies.pop_front() {
                return (status, body, lost.is_some());
            }
            let selector = url
                .query_pairs()
                .find(|(k, _)| k == "labelSelector")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<_> = state
                .rows
                .iter()
                .filter(|(key, value)| {
                    key.starts_with(&format!("{path}/"))
                        && selector
                            .split(',')
                            .filter(|term| !term.is_empty())
                            .all(|term| {
                                let (key, expected) = term.split_once('=').unwrap();
                                value["metadata"]["labels"][key] == expected
                            })
                })
                .map(|(_, v)| v.clone())
                .collect();
            (
                200,
                json!({"apiVersion":"v1","kind":"PersistentVolumeClaimList","metadata":{"resourceVersion":state.version.to_string()},"items":items}),
            )
        }
        "GET" if path == super::fixture_watch::NETPOL_PREFIX => {
            super::fixture_watch::list_network_policies(&mut state, path, &url)
        }
        "GET" => state
            .rows
            .get(path)
            .cloned()
            .map(|row| (200, row))
            .unwrap_or_else(|| (404, not_found(path))),
        "POST" => {
            let key = format!("{path}/{}", body["metadata"]["name"].as_str().unwrap());
            if state.rows.contains_key(&key) {
                (409, conflict)
            } else {
                state.version += 1;
                let mut row = body;
                row["metadata"]["uid"] = json!(format!("uid-{}", state.version));
                row["metadata"]["resourceVersion"] = json!(state.version.to_string());
                row["metadata"]["generation"] = json!(1);
                state.rows.insert(key, row.clone());
                (201, row)
            }
        }
        "PATCH" => {
            let current = state.rows.get(path).unwrap();
            assert_eq!(body["metadata"]["uid"], current["metadata"]["uid"]);
            assert_eq!(
                body["metadata"]["resourceVersion"],
                current["metadata"]["resourceVersion"]
            );
            if let Some(index) = state.conflict.iter().position(|pending| pending == &call) {
                let version = current["metadata"]["resourceVersion"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                state.conflict.remove(index);
                state.version = state.version.max(version) + 1;
                let fresh_version = state.version.to_string();
                let status = state.concurrent_patch_status.remove(path);
                let row = state.rows.get_mut(path).unwrap();
                row["metadata"]["resourceVersion"] = json!(fresh_version);
                if let Some(status) = status {
                    row["status"] = status;
                }
                return (409, conflict, false);
            }
            let mut next = current.clone();
            merge(&mut next, &body);
            state.version += 1;
            next["metadata"]["resourceVersion"] = json!(state.version.to_string());
            if body.get("spec").is_some()
                || (state.native_annotation_generation
                    && path.ends_with("/sandboxes/warm-member")
                    && body["metadata"]["annotations"]
                        .get(NATIVE_HOME_ANNOTATION)
                        .is_some())
            {
                next["metadata"]["generation"] =
                    json!(next["metadata"]["generation"].as_u64().unwrap() + 1);
            }
            state.rows.insert(path.into(), next.clone());
            (200, next)
        }
        "DELETE" => {
            let Some(current) = state.rows.get(path) else {
                return (404, not_found(path), lost.is_some());
            };
            assert!(
                !body["preconditions"]["uid"].is_null()
                    && !body["preconditions"]["resourceVersion"].is_null(),
                "DELETE requires UID and resourceVersion preconditions"
            );
            if path.starts_with(&format!("{}/sandboxwarmpools/", prefix())) {
                assert!(matches!(
                    body["propagationPolicy"].as_str(),
                    Some("Foreground" | "Orphan")
                ));
            } else if path.starts_with(prefix()) {
                assert_eq!(body["propagationPolicy"], "Foreground");
            }
            if let Some(index) = state
                .precondition_failed
                .iter()
                .position(|pending| pending == &call)
            {
                state.precondition_failed.remove(index);
                state.version += 1;
                let version = state.version.to_string();
                state.rows.get_mut(path).unwrap()["metadata"]["resourceVersion"] = json!(version);
                return (
                    412,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"PreconditionFailed","message":"precondition failed","code":412}),
                    false,
                );
            }
            if body["preconditions"]["uid"] != current["metadata"]["uid"]
                || body["preconditions"]["resourceVersion"]
                    != current["metadata"]["resourceVersion"]
            {
                return (409, conflict, false);
            }
            if let Some(index) = state.conflict.iter().position(|pending| pending == &call) {
                state.conflict.remove(index);
                state.version += 1;
                let version = state.version.to_string();
                state.rows.get_mut(path).unwrap()["metadata"]["resourceVersion"] = json!(version);
                return (409, conflict, false);
            }
            state.rows.remove(path);
            (200, success)
        }
        _ => panic!("unexpected fixture HTTP method"),
    };
    super::read_fixture::after_write_reply(&mut state, &call, (status, result), lost.is_some())
}

fn merge(actual: &mut Value, patch: &Value) {
    if let Some(fields) = patch.as_object() {
        for (key, value) in fields {
            if value.is_null() {
                actual.as_object_mut().map(|fields| fields.remove(key));
            } else {
                merge(&mut actual[key], value);
            }
        }
    } else {
        *actual = patch.clone();
    }
}

pub(super) fn prefix() -> &'static str {
    "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test"
}
pub(super) fn seed_path() -> &'static str {
    "/apis/snapshot.storage.k8s.io/v1/namespaces/cma-test/volumesnapshots/seed"
}
