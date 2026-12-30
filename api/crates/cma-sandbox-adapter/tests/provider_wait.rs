use std::{
    convert::Infallible,
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use bytes::Bytes;
use cma_sandbox_adapter::{
    agent_sandbox::{AgentSandboxClient, AgentSandboxConfig, PoolProjection, PoolReflectorCache},
    RuntimeHandle,
};
use futures_util::{stream, StreamExt};
use http::{Request, Response};
use http_body_util::StreamBody;
use hyper::body::Frame;
use k8s_openapi::jiff::Timestamp;
use kube::{client::Body, Client};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const NAME: &str = "retained-home";
const HANDLE: &str = "agent-sandbox:retained-home:member-uid";

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn listen(&self) -> tracing::dispatcher::DefaultGuard {
        let sink = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_writer(move || sink.clone())
                .finish(),
        )
    }
    fn records(&self) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains("Native provider readiness wait"))
            .map(String::from)
            .collect()
    }
    fn one(&self, outcome: &str) -> String {
        let lines = self.records();
        assert_eq!(lines.len(), 1, "one provider wait record");
        let line = &lines[0];
        assert!(line.contains(&format!("outcome=\"{outcome}\"")), "{line}");
        assert!(
            line.contains(&format!("runtime_digest=\"{:x}\"", Sha256::digest(HANDLE))),
            "{line}"
        );
        for private in [
            NAME,
            "member-uid",
            "pod-uid",
            "192.0.2.7",
            "private-message",
            "private-image",
        ] {
            assert!(!line.contains(private), "{line}");
        }
        line.clone()
    }
}

fn member(uid: &str) -> Value {
    json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":NAME,"namespace":"test","uid":uid,"resourceVersion":"1","generation":4,
            "labels":{"cma/control-plane":"test"},"annotations":{"cma/runtime-generation":"4"}},
        "status":{"conditions":[{"type":"Ready","status":"True","observedGeneration":4}]}})
}

fn pod(start_ms: u64) -> Value {
    let origin = Timestamp::now().as_millisecond();
    let stamp = |offset: u64| {
        Timestamp::from_millisecond(origin + offset as i64)
            .unwrap()
            .to_string()
    };
    let hash = NAME.bytes().fold(2166136261_u32, |hash, b| {
        (hash ^ u32::from(b)).wrapping_mul(16777619)
    });
    json!({"apiVersion":"v1","kind":"Pod","metadata":{"name":NAME,"namespace":"test","uid":"pod-uid",
        "resourceVersion":"2","creationTimestamp":stamp(0),"labels":{"cma/control-plane":"test",
        "agents.x-k8s.io/sandbox-name-hash":format!("{hash:08x}")},"ownerReferences":[
        {"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":NAME,"uid":"member-uid","controller":true}]},
        "status":{"phase":"Running","podIP":"192.0.2.7","conditions":[
        {"type":"PodScheduled","status":"True","lastTransitionTime":stamp(0),"message":"private-message"},
        {"type":"Ready","status":"True","lastTransitionTime":stamp(start_ms)}],
        "containerStatuses":[{"name":"runtime","ready":true,"image":"private-image","imageID":"fixture",
        "containerID":"containerd://fixture","restartCount":0,"state":{"running":{"startedAt":stamp(start_ms)}}}]}})
}

// The service serves only the two existing field-selected watches. Any additional read fails here.
fn client(member: Value, pod: Value, delivery_ms: u64, reconnect: bool) -> AgentSandboxClient {
    let mut pod_connections = 0;
    let mut member_connections = 0;
    let service = tower::service_fn(move |req: Request<Body>| {
        let uri = req.uri().to_string();
        assert!(
            uri.contains("watch=true") && uri.contains("metadata.name%3Dretained-home"),
            "{uri}"
        );
        let (delay, item) = if uri.contains("/pods?") {
            pod_connections += 1;
            assert!(pod_connections <= 1 + usize::from(reconnect));
            if reconnect && pod_connections == 1 {
                (
                    0,
                    json!({"type":"ERROR","object":{"apiVersion":"v1","kind":"Status","status":"Failure",
                    "code":410,"message":"private-message","reason":"Gone"}}),
                )
            } else {
                (delivery_ms, json!({"type":"ADDED","object":pod}))
            }
        } else {
            assert!(uri.contains("/sandboxes?"));
            member_connections += 1;
            assert_eq!(member_connections, 1);
            (0, json!({"type":"ADDED","object":member}))
        };
        let events = stream::once(async move {
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            Ok::<_, Infallible>(Frame::data(Bytes::from(format!("{item}\n"))))
        })
        .chain(stream::pending());
        async move { Ok::<_, Infallible>(Response::new(StreamBody::new(events))) }
    });
    reflected_client(Client::new(service, "test"))
}

fn reflected_client(client: Client) -> AgentSandboxClient {
    let config = AgentSandboxConfig {
        namespace: "test".into(),
        deployment: "test".into(),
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
    AgentSandboxClient::new(client, config, "fixture")
        .unwrap()
        .with_warm_pool_v2_reflector(Arc::new(PoolReflectorCache::from_projection(
            PoolProjection::default(),
        )))
}

fn ms(line: &str, field: &str) -> i64 {
    line.split_whitespace()
        .find_map(|token| token.split_once('=').filter(|(k, _)| *k == field))
        .unwrap_or_else(|| panic!("missing {field} in {line}"))
        .1
        .parse()
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn slow_wait_distinguishes_provider_startup_from_delayed_watch_delivery() {
    for delay in [87_921, 88_054] {
        for start in [delay, 10] {
            let logs = Logs::default();
            let _guard = logs.listen();
            let binding = client(member("member-uid"), pod(start), delay, true)
                .wait_ready(&RuntimeHandle(HANDLE.into()), Duration::from_secs(180))
                .await
                .unwrap();
            assert_eq!(binding.pod_uid, "pod-uid");
            let line = logs.one("ready");
            assert!(
                line.contains(&format!(
                    "pod_uid_digest=\"{:x}\"",
                    Sha256::digest("pod-uid")
                )),
                "{line}"
            );
            assert_eq!(ms(&line, "pod_reconnects"), 1);
            assert_eq!(ms(&line, "member_reconnects"), 0);
            assert_eq!(ms(&line, "observed_generation"), 4);
            assert_eq!(
                ms(&line, "runtime_started_ms") - ms(&line, "pod_scheduled_ms"),
                start as i64
            );
            assert_eq!(ms(&line, "pod_created_ms"), ms(&line, "pod_scheduled_ms"));
            assert_eq!(ms(&line, "pod_ready_ms"), ms(&line, "runtime_started_ms"));
            assert!(
                (delay as i64..=delay as i64 + 2).contains(&ms(&line, "pod_seen_ms")),
                "{line}"
            );
            let delivery_lag = ms(&line, "pod_update_ms") - ms(&line, "runtime_started_ms");
            if start == delay {
                assert!(delivery_lag.abs() < 5_000, "{line}");
            } else {
                assert!(delivery_lag > 80_000, "{line}");
            }
            assert_eq!(ms(&line, "pod_update_ms"), ms(&line, "elapsed_ms"));
            assert!(ms(&line, "member_seen_ms") < 10);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn caller_deadline_and_provider_timeout_each_emit_one_partial_wait() {
    for caller_expires in [true, false] {
        let logs = Logs::default();
        let _guard = logs.listen();
        let client = client(member("member-uid"), pod(1), 88_054, false);
        let handle = RuntimeHandle(HANDLE.into());
        let (inner, outer) = if caller_expires { (180, 88) } else { (1, 180) };
        let result = tokio::time::timeout(
            Duration::from_secs(outer),
            client.wait_ready(&handle, Duration::from_secs(inner)),
        )
        .await;
        let line = if caller_expires {
            assert!(result.is_err());
            logs.one("caller_cancelled")
        } else {
            assert!(result
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("Sandbox readiness is still pending"));
            logs.one("timeout")
        };
        assert!(line.contains("pod_state=\"unsynced\"") && line.contains("member_state=\"ready\""));
        assert!(!line.contains("runtime_started_ms="));
    }
}

#[tokio::test(start_paused = true)]
async fn quick_success_is_quiet_and_quick_authority_failure_is_recorded_once() {
    let logs = Logs::default();
    let _guard = logs.listen();
    let handle = RuntimeHandle(HANDLE.into());
    client(member("member-uid"), pod(1), 2, false)
        .wait_ready(&handle, Duration::from_secs(5))
        .await
        .unwrap();
    assert!(logs.records().is_empty());
    let result = client(member("replacement"), pod(1), 2, false)
        .wait_ready(&handle, Duration::from_secs(5))
        .await;
    assert!(result.unwrap_err().to_string().contains("different UID"));
    assert!(logs.one("error").contains("member_state=\"replaced\""));
}

#[tokio::test(start_paused = true)]
async fn pending_and_foreign_pods_report_only_attributable_evidence() {
    for foreign in [false, true] {
        let logs = Logs::default();
        let _guard = logs.listen();
        let mut p = pod(1);
        p["spec"] = json!({});
        p["status"] = json!({"phase":"Pending","conditions":[{"type":"PodScheduled",
            "status":"False","reason":"Unschedulable","message":"private-message"}]});
        if foreign {
            p["metadata"]["ownerReferences"][0]["uid"] = json!("replacement");
        }
        let result = client(member("member-uid"), p, 1, false)
            .wait_ready(&RuntimeHandle(HANDLE.into()), Duration::from_secs(3))
            .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Sandbox readiness is still pending"));
        let line = logs.one("timeout");
        let state = if foreign { "foreign" } else { "unschedulable" };
        assert!(line.contains(&format!("pod_state=\"{state}\"")), "{line}");
        assert_eq!(line.contains("pod_created_ms="), !foreign);
        assert_eq!(line.contains("pod_uid_digest="), !foreign);
        assert!(!line.contains("runtime_started_ms="));
    }
}

#[path = "provider_wait/reconnect.rs"]
mod reconnect;
