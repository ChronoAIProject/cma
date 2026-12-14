//! Streaming Watch and static NetworkPolicy extensions for `pool/fixture.rs`.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

use super::fixture::State;

pub(super) const NETPOL_PREFIX: &str =
    "/apis/networking.k8s.io/v1/namespaces/cma-test/networkpolicies";

#[derive(Clone)]
pub(super) enum WatchScript {
    /// Stream each JSON watch event as an NDJSON HTTP chunk and close cleanly.
    Events(Vec<Value>),
    /// Stream initial events, stay open until `Notify` triggers, then close cleanly.
    HoldUntil {
        events: Vec<Value>,
        release: Arc<Notify>,
    },
}

#[derive(Default)]
pub(super) struct WatchHub {
    pub scripts: BTreeMap<String, VecDeque<WatchScript>>,
    pub live_events: BTreeMap<String, VecDeque<Value>>,
    pub notify: Arc<Notify>,
}

impl WatchHub {
    pub fn push_script(&mut self, path: &str, script: WatchScript) {
        self.scripts
            .entry(path.to_owned())
            .or_default()
            .push_back(script);
    }

    pub fn push_live_event(&mut self, path: &str, event: Value) {
        self.live_events
            .entry(path.to_owned())
            .or_default()
            .push_back(event);
        self.notify.notify_waiters();
    }
}

pub(super) fn list_network_policies(
    state: &mut State,
    path: &str,
    url: &reqwest::Url,
) -> (u16, Value) {
    state
        .list_queries
        .push(url.query().unwrap_or_default().into());
    if let Some((status, body)) = state.list_replies.pop_front() {
        return (status, body);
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
                        let (k, expected) = term.split_once('=').unwrap();
                        value["metadata"]["labels"][k] == expected
                    })
        })
        .map(|(_, v)| v.clone())
        .collect();
    (
        200,
        json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "NetworkPolicyList",
            "metadata": {"resourceVersion": state.version_string()},
            "items": items
        }),
    )
}

pub(super) async fn serve_watch(
    mut socket: tokio::net::TcpStream,
    state: Arc<Mutex<State>>,
    raw_path: String,
) {
    let url = reqwest::Url::parse(&format!("http://fixture{raw_path}")).unwrap();
    let path = url.path().to_owned();
    let field_selector = url
        .query_pairs()
        .find(|(k, _)| k == "fieldSelector")
        .map(|(_, v)| v.into_owned());
    let send_initial_events = url
        .query_pairs()
        .any(|(k, v)| k == "sendInitialEvents" && v == "true");
    let (script, notify) = {
        let mut locked = state.lock().unwrap();
        locked.calls.push((
            format!("WATCH {path}"),
            json!(url.query().unwrap_or_default()),
        ));
        let script = locked
            .watch
            .scripts
            .get_mut(&path)
            .and_then(VecDeque::pop_front);
        let notify = locked.watch.notify.clone();
        (script, notify)
    };

    if let Some(script) = script {
        match script {
            WatchScript::Events(events) => {
                if write_chunked_header(&mut socket).await.is_err() {
                    return;
                }
                for event in events {
                    if write_json_chunk(&mut socket, &event).await.is_err() {
                        return;
                    }
                }
                let _ = socket.write_all(b"0\r\n\r\n").await;
                return;
            }
            WatchScript::HoldUntil { events, release } => {
                let released = release.notified();
                tokio::pin!(released);
                released.as_mut().enable();
                if write_chunked_header(&mut socket).await.is_err() {
                    return;
                }
                for event in events {
                    if write_json_chunk(&mut socket, &event).await.is_err() {
                        return;
                    }
                }
                released.await;
                let _ = socket.write_all(b"0\r\n\r\n").await;
                return;
            }
        }
    }

    if write_chunked_header(&mut socket).await.is_err() {
        return;
    }

    if send_initial_events && field_selector.is_none() && path.ends_with("/pods") {
        let (rows, version, gate) = {
            let mut state = state.lock().unwrap();
            let prefix = format!("{path}/");
            let rows = state
                .rows
                .iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .map(|(_, row)| row.clone())
                .collect::<Vec<_>>();
            (
                rows,
                state.version_string(),
                state.take_gate(&format!("WATCH {path}")),
            )
        };
        if let Some(gate) = gate {
            gate.entered.notify_one();
            gate.release.notified().await;
            if gate.disconnect.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
        }
        for row in rows {
            if write_json_chunk(&mut socket, &json!({"type":"ADDED","object":row}))
                .await
                .is_err()
            {
                return;
            }
        }
        let end = json!({"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod","metadata":{
            "resourceVersion":version,"annotations":{"k8s.io/initial-events-end":"true"}}}});
        let _ = write_json_chunk(&mut socket, &end).await;
        let _ = socket.write_all(b"0\r\n\r\n").await;
        return;
    }

    // Kubernetes 1.27+ WatchList single-object stream (`sendInitialEvents=true` +
    // `fieldSelector=metadata.name={name}`): immediately emit `ADDED` if the named row
    // exists, followed immediately by the `k8s.io/initial-events-end` BOOKMARK, then
    // stream subsequent live row mutations while the client keeps the stream open.
    if send_initial_events {
        if let Some(target_name) = field_selector
            .as_deref()
            .and_then(|s| s.strip_prefix("metadata.name="))
        {
            let key = format!("{path}/{target_name}");
            let (mut last_seen, rv) = {
                let locked = state.lock().unwrap();
                (locked.rows.get(&key).cloned(), locked.version_string())
            };
            if let Some(ref row) = last_seen {
                if write_json_chunk(&mut socket, &json!({"type": "ADDED", "object": row}))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let (api_version, kind) = bookmark_type_for_path(&path);
            let bookmark = json!({
                "type": "BOOKMARK",
                "object": {
                    "apiVersion": api_version,
                    "kind": kind,
                    "metadata": {
                        "resourceVersion": rv,
                        "annotations": { "k8s.io/initial-events-end": "true" }
                    }
                }
            });
            if write_json_chunk(&mut socket, &bookmark).await.is_err() {
                return;
            }
            loop {
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let current = state.lock().unwrap().rows.get(&key).cloned();
                if current != last_seen {
                    let event = match (&last_seen, &current) {
                        (None, Some(row)) => json!({"type": "ADDED", "object": row}),
                        (Some(_), Some(row)) => json!({"type": "MODIFIED", "object": row}),
                        (Some(prev), None) => json!({"type": "DELETED", "object": prev}),
                        (None, None) => unreachable!(),
                    };
                    last_seen = current;
                    if write_json_chunk(&mut socket, &event).await.is_err() {
                        return;
                    }
                } else {
                    let mut eof_buf = [0u8; 1];
                    tokio::select! {
                        _ = notified => {}
                        res = socket.read(&mut eof_buf) => {
                            if matches!(res, Ok(0) | Err(_)) {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }

    // Field-selected single-claim watch: emit MODIFIED as soon as status.sandbox.name appears.
    if let Some(claim_name) = field_selector
        .as_deref()
        .and_then(|s| s.strip_prefix("metadata.name="))
    {
        let key = format!("{path}/{claim_name}");
        loop {
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let assigned = {
                let locked = state.lock().unwrap();
                locked.rows.get(&key).cloned().filter(|row| {
                    row.pointer("/status/sandbox/name")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                })
            };
            if let Some(row) = assigned {
                let _ = write_json_chunk(&mut socket, &json!({"type": "MODIFIED", "object": row}))
                    .await;
                let _ = socket.write_all(b"0\r\n\r\n").await;
                return;
            }
            notified.await;
        }
    }

    // Default live stream: drain queued live_events for this path as they arrive.
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let pending = {
            let mut locked = state.lock().unwrap();
            locked
                .watch
                .live_events
                .get_mut(&path)
                .and_then(VecDeque::pop_front)
        };
        if let Some(event) = pending {
            let is_error = event["type"] == "ERROR";
            if write_json_chunk(&mut socket, &event).await.is_err() {
                return;
            }
            if is_error {
                let _ = socket.write_all(b"0\r\n\r\n").await;
                return;
            }
        } else {
            notified.await;
        }
    }
}

async fn write_chunked_header(socket: &mut tokio::net::TcpStream) -> std::io::Result<()> {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n",
        )
        .await
}

async fn write_json_chunk(
    socket: &mut tokio::net::TcpStream,
    event: &Value,
) -> std::io::Result<()> {
    let mut line = event.to_string();
    line.push('\n');
    let frame = format!("{:x}\r\n{line}\r\n", line.len());
    socket.write_all(frame.as_bytes()).await?;
    socket.flush().await
}

fn bookmark_type_for_path(path: &str) -> (&'static str, &'static str) {
    if path.ends_with("/pods") {
        ("v1", "Pod")
    } else if path.ends_with("/persistentvolumeclaims") {
        ("v1", "PersistentVolumeClaim")
    } else if path.ends_with("/networkpolicies") {
        ("networking.k8s.io/v1", "NetworkPolicy")
    } else if path.ends_with("/sandboxes") {
        ("agents.x-k8s.io/v1beta1", "Sandbox")
    } else if path.ends_with("/sandboxclaims") {
        ("extensions.agents.x-k8s.io/v1beta1", "SandboxClaim")
    } else if path.ends_with("/sandboxtemplates") {
        ("extensions.agents.x-k8s.io/v1beta1", "SandboxTemplate")
    } else {
        ("extensions.agents.x-k8s.io/v1beta1", "SandboxWarmPool")
    }
}
