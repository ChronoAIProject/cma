//! Streaming Watch and static NetworkPolicy extensions for `pool/fixture.rs`.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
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
    /// Return a non-200 Kubernetes Status error before starting a stream (e.g. 410 Gone).
    StatusError(u16, Value),
    /// Drop the TCP connection immediately to test transport disconnect resilience.
    Disconnect,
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
    let (script, notify) = {
        let mut locked = state.lock().unwrap();
        locked
            .calls
            .push((format!("WATCH {path}"), json!(url.query().unwrap_or_default())));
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
            WatchScript::Disconnect => return,
            WatchScript::StatusError(code, body) => {
                let bytes = body.to_string();
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {code} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
                            bytes.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                return;
            }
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
                let _ = write_json_chunk(
                    &mut socket,
                    &json!({"type": "MODIFIED", "object": row}),
                )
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
