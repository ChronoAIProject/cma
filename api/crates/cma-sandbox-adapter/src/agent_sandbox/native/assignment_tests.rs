use super::*;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        handshake::server::{Request, Response},
        Message,
    },
};
use tracing::instrument::WithSubscriber;

#[derive(Clone, Copy)]
enum Mode {
    Success,
    Failure,
    MissingStatus,
    WrongReceipt,
    LargeStdout,
    LargeStderr,
    ReplacedPod,
    ChangedSpec,
    ChangedAnnotation,
    PermanentRefusal {
        exit_code: i32,
        stderr: &'static str,
        early_exit: bool,
    },
    PermanentRefusalEchoPayload,
    TransientOnceThenSuccess {
        status: Option<(&'static str, Option<&'static str>, Option<i32>)>,
        stderr: &'static str,
    },
    OversizedStderrOnceThenSuccess {
        typed_refusal_json: bool,
        success_status: bool,
    },
    SuccessBadStdoutOnceThenSuccess {
        stdout: &'static [u8],
    },
}

struct Fixture {
    client: AgentSandboxClient,
    calls: Arc<AtomicUsize>,
    executions: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn binding() -> PodBinding {
    PodBinding {
        sandbox_name: "claimed".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "claimed".into(),
        pod_uid: "original-pod".into(),
        pod_ip: "10.0.0.1".parse().unwrap(),
        runtime_container_id: None,
        runtime_restart_count: None,
        runtime_generation: Some(2),
    }
}

fn object() -> Value {
    json!({"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{"name":"claimed","namespace":"cma-test","uid":"sandbox-uid","resourceVersion":"7","generation":1,
            "labels":{"cma/control-plane":"cma-test"},
            "annotations":{"cma/sandbox":"logical-sandbox","cma/runtime-generation":"2","cma/home-identity":"a".repeat(43)}},
        "spec":{"operatingMode":"Running"},
        "status":{"conditions":[{"type":"Ready","status":"True","observedGeneration":1}]}})
}

fn pods(replaced: bool) -> Value {
    json!({"apiVersion":"v1","kind":"Pod",
        "metadata":{"name":"claimed","namespace":"cma-test","uid":if replaced {"replacement-pod"} else {"original-pod"},
            "labels":{"cma/control-plane":"cma-test",super::super::pods::TRACKING_LABEL:super::super::pods::name_hash("claimed")},
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"claimed","uid":"sandbox-uid","controller":true}]},
        "status":{"phase":"Running","podIP":"10.0.0.1","conditions":[{"type":"Ready","status":"True"}]}})
}

impl Fixture {
    async fn start(mode: Mode) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let executions = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let executed = executions.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut header = vec![0; 8192];
                let length = loop {
                    let count = socket.peek(&mut header).await.unwrap();
                    assert_ne!(count, 0);
                    if header[..count].windows(4).any(|w| w == b"\r\n\r\n") {
                        break count;
                    }
                    tokio::task::yield_now().await;
                };
                let head = String::from_utf8_lossy(&header[..length]);
                let line = head.lines().next().unwrap();
                let path = line.split_whitespace().nth(1).unwrap();
                seen.fetch_add(1, Ordering::SeqCst);
                if path.contains("/exec?") {
                    assert!(line.starts_with("GET "));
                    // tungstenite's handshake callback requires this response type.
                    #[allow(clippy::result_large_err)]
                    let mut ws =
                        accept_hdr_async(socket, |request: &Request, mut response: Response| {
                            let url = url::Url::parse(&format!("http://fixture{}", request.uri()))
                                .unwrap();
                            let parameters: Vec<_> = url
                                .query_pairs()
                                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                                .collect();
                            let commands: Vec<_> = parameters
                                .iter()
                                .filter(|(k, _)| k == "command")
                                .map(|(_, v)| v.as_str())
                                .collect();
                            assert_eq!(
                                commands,
                                ["/usr/local/bin/layer4-runtime", "--assign-runtime"]
                            );
                            for (key, value) in [
                                ("container", "runtime"),
                                ("stdin", "true"),
                                ("stdout", "true"),
                                ("stderr", "true"),
                            ] {
                                assert!(parameters.iter().any(|(k, v)| k == key && v == value));
                            }
                            assert!(!parameters.iter().any(|(k, v)| k == "tty" && v == "true"));
                            assert!(!request.uri().to_string().contains("CHRONO_"));
                            response.headers_mut().insert(
                                "sec-websocket-protocol",
                                "v5.channel.k8s.io".parse().unwrap(),
                            );
                            Ok(response)
                        })
                        .await
                        .unwrap();
                    if let Mode::PermanentRefusal {
                        exit_code,
                        stderr: err_text,
                        early_exit: true,
                    } = mode
                    {
                        executed.fetch_add(1, Ordering::SeqCst);
                        let mut stderr = vec![2];
                        stderr.extend_from_slice(err_text.as_bytes());
                        let _ = ws.send(Message::Binary(stderr)).await;
                        let mut status = vec![3];
                        status.extend(
                            serde_json::to_vec(&kube_status(
                                "Failure",
                                Some("NonZeroExitCode"),
                                Some(exit_code),
                                None,
                            ))
                            .unwrap(),
                        );
                        let _ = ws.send(Message::Binary(status)).await;
                        let _ = ws.close(None).await;
                        continue;
                    }
                    let mut input = Vec::new();
                    while let Some(message) = ws.next().await {
                        let Message::Binary(bytes) = message.unwrap() else {
                            continue;
                        };
                        if bytes.as_ref() == [255, 0] {
                            break;
                        }
                        assert_eq!(bytes[0], 0);
                        input.extend_from_slice(&bytes[1..]);
                    }
                    let request: RuntimeBootstrapRequest = serde_json::from_slice(&input).unwrap();
                    request.validate().unwrap();
                    let attempt = executed.fetch_add(1, Ordering::SeqCst);
                    match mode {
                        Mode::PermanentRefusal {
                            exit_code,
                            stderr: err_text,
                            early_exit: false,
                        } => {
                            let mut stderr = vec![2];
                            stderr.extend_from_slice(err_text.as_bytes());
                            let _ = ws.send(Message::Binary(stderr)).await;
                            let mut status = vec![3];
                            status.extend(
                                serde_json::to_vec(&kube_status(
                                    "Failure",
                                    Some("NonZeroExitCode"),
                                    Some(exit_code),
                                    Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                ))
                                .unwrap(),
                            );
                            let _ = ws.send(Message::Binary(status)).await;
                            let _ = ws.close(None).await;
                            continue;
                        }
                        Mode::PermanentRefusalEchoPayload => {
                            let mut stderr = vec![2];
                            stderr.extend(
                                serde_json::to_vec(&json!({
                                    "error": "echoed_payload",
                                    "contract": "invalid",
                                    "payload": String::from_utf8_lossy(&input),
                                }))
                                .unwrap(),
                            );
                            stderr.push(b'\n');
                            let _ = ws.send(Message::Binary(stderr)).await;
                            let mut status = vec![3];
                            status.extend(
                                serde_json::to_vec(&kube_status(
                                    "Failure",
                                    Some("NonZeroExitCode"),
                                    Some(1),
                                    Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                ))
                                .unwrap(),
                            );
                            let _ = ws.send(Message::Binary(status)).await;
                            let _ = ws.close(None).await;
                            continue;
                        }
                        Mode::TransientOnceThenSuccess {
                            status: failure_status,
                            stderr: err_text,
                        } if attempt == 0 => {
                            if !err_text.is_empty() {
                                let mut stderr = vec![2];
                                stderr.extend_from_slice(err_text.as_bytes());
                                let _ = ws.send(Message::Binary(stderr)).await;
                            }
                            if let Some((status_name, reason, exit_code)) = failure_status {
                                let mut status = vec![3];
                                status.extend(
                                    serde_json::to_vec(&kube_status(
                                        status_name,
                                        reason,
                                        exit_code,
                                        Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                    ))
                                    .unwrap(),
                                );
                                let _ = ws.send(Message::Binary(status)).await;
                            }
                            let _ = ws.close(None).await;
                            continue;
                        }
                        Mode::OversizedStderrOnceThenSuccess {
                            typed_refusal_json,
                            success_status,
                        } if attempt == 0 => {
                            if success_status {
                                let receipt =
                                    RuntimeBootstrapReceipt::for_request(&request).unwrap();
                                let mut stdout = vec![1];
                                stdout.extend(serde_json::to_vec(&receipt).unwrap());
                                let _ = ws.send(Message::Binary(stdout)).await;
                            }
                            let mut stderr = vec![2];
                            if typed_refusal_json {
                                stderr.extend(
                                    format!(
                                        "{{\"error\":\"{}\",\"contract\":\"invalid\"}}\n",
                                        "a".repeat(STDERR_LIMIT)
                                    )
                                    .into_bytes(),
                                );
                            } else {
                                stderr.resize(STDERR_LIMIT + 2, b'e');
                            }
                            let _ = ws.send(Message::Binary(stderr)).await;
                            let mut status = vec![3];
                            let payload = if success_status {
                                kube_status(
                                    "Success",
                                    None,
                                    None,
                                    Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                )
                            } else {
                                kube_status(
                                    "Failure",
                                    Some("NonZeroExitCode"),
                                    Some(1),
                                    Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                )
                            };
                            status.extend(serde_json::to_vec(&payload).unwrap());
                            let _ = ws.send(Message::Binary(status)).await;
                            let _ = ws.close(None).await;
                            continue;
                        }
                        Mode::SuccessBadStdoutOnceThenSuccess { stdout: bad_stdout }
                            if attempt == 0 =>
                        {
                            if !bad_stdout.is_empty() {
                                let mut stdout = vec![1];
                                stdout.extend_from_slice(bad_stdout);
                                let _ = ws.send(Message::Binary(stdout)).await;
                            }
                            let mut status = vec![3];
                            status.extend(
                                serde_json::to_vec(&kube_status(
                                    "Success",
                                    None,
                                    None,
                                    Some(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]),
                                ))
                                .unwrap(),
                            );
                            let _ = ws.send(Message::Binary(status)).await;
                            let _ = ws.close(None).await;
                            continue;
                        }
                        _ => {}
                    }
                    let mut receipt = RuntimeBootstrapReceipt::for_request(&request).unwrap();
                    if matches!(mode, Mode::WrongReceipt) {
                        receipt.pod_uid = "another-pod".into();
                    }
                    let mut stdout = vec![1];
                    stdout.extend(serde_json::to_vec(&receipt).unwrap());
                    if matches!(mode, Mode::LargeStdout) {
                        stdout = vec![b'x'; RECEIPT_LIMIT + 2];
                        stdout[0] = 1;
                    }
                    ws.send(Message::Binary(stdout)).await.unwrap();
                    let mut stderr = vec![2];
                    if matches!(mode, Mode::LargeStderr) {
                        stderr.extend(vec![b'x'; STDERR_LIMIT + 1]);
                    } else {
                        // Even a buggy CLI that echoes the payload must not leak it
                        // through AdapterError or caller logs.
                        stderr.extend(input);
                    }
                    ws.send(Message::Binary(stderr)).await.unwrap();
                    if matches!(mode, Mode::LargeStdout | Mode::LargeStderr) {
                        // No EOF/status: the sender must enforce the stream bound.
                        while ws.next().await.is_some_and(|m| m.is_ok()) {}
                    } else if !matches!(mode, Mode::MissingStatus) {
                        let mut status = vec![3];
                        status.extend(
                            serde_json::to_vec(&json!({"apiVersion":"v1","kind":"Status",
                            "status": if matches!(mode, Mode::Failure) {"Failure"} else {"Success"},
                            "message": request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]}))
                            .unwrap(),
                        );
                        let _ = ws.send(Message::Binary(status)).await;
                    }
                    let _ = ws.close(None).await;
                    continue;
                }
                assert!(line.starts_with("GET "));
                let after = executed.load(Ordering::SeqCst) > 0;
                let value = if path == "/api/v1/namespaces/cma-test/pods/claimed" {
                    pods(after && matches!(mode, Mode::ReplacedPod))
                } else {
                    assert_eq!(
                        path,
                        "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes/claimed"
                    );
                    let mut value = object();
                    if after && matches!(mode, Mode::ChangedSpec) {
                        value["spec"]["service"] = json!(true);
                    }
                    if after && matches!(mode, Mode::ChangedAnnotation) {
                        value["metadata"]["annotations"]["cma/fixture-drift"] = json!("changed");
                    }
                    value
                };
                let mut consumed = vec![0; length];
                socket.read_exact(&mut consumed).await.unwrap();
                let body = value.to_string();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let client = AgentSandboxClient::new(
            kube::Client::try_from(kube::Config::new(
                format!("http://{address}").parse().unwrap(),
            ))
            .unwrap(),
            super::super::tests::config(),
            "fixture",
        )
        .unwrap();
        Self {
            client,
            calls,
            executions,
            task,
        }
    }

    fn request(&self) -> RuntimeBootstrapRequest {
        RuntimeBootstrapRequest {
            version: cma_runtime_wire::runtime_versions::RUNTIME_BOOTSTRAP_VERSION,
            staging_startup_failure: None,
            staging_startup_confirmed: false,
            pod_uid: "original-pod".into(),
            environment: BTreeMap::from([
                ("CHRONO_SANDBOX_ID".into(), "logical-sandbox".into()),
                ("CHRONO_RUNTIME_GENERATION".into(), "2".into()),
                ("CHRONO_RUNTIME_HOME_IDENTITY".into(), "a".repeat(43)),
                (
                    "CHRONO_RUNTIME_CONTROL_TOKEN".into(),
                    self.client.control_token("claimed"),
                ),
            ]),
        }
    }

    async fn assign(&self, request: &RuntimeBootstrapRequest) -> Result<RuntimeBootstrapReceipt> {
        tokio::time::timeout(
            Duration::from_secs(3),
            self.client.assign_runtime(
                &RuntimeHandle("agent-sandbox:claimed:sandbox-uid".into()),
                &binding(),
                request,
            ),
        )
        .await
        .expect("assignment must finish within test deadline")
    }
}

#[tokio::test]
async fn exec_uses_only_stdin_and_accepts_exact_successful_receipt_after_identity_recheck() {
    let fixture = Fixture::start(Mode::Success).await;
    let request = fixture.request();
    for _ in 0..2 {
        fixture
            .assign(&request)
            .await
            .unwrap()
            .validate_for(&request)
            .unwrap();
    }
    assert_eq!(fixture.executions.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races() {
    for mode in [
        Mode::Failure,
        Mode::MissingStatus,
        Mode::WrongReceipt,
        Mode::LargeStdout,
        Mode::LargeStderr,
        Mode::ReplacedPod,
        Mode::ChangedSpec,
        Mode::ChangedAnnotation,
    ] {
        let fixture = Fixture::start(mode).await;
        let request = fixture.request();
        let error = fixture.assign(&request).await.unwrap_err();
        match mode {
            Mode::Failure | Mode::MissingStatus | Mode::LargeStdout | Mode::LargeStderr => {
                assert!(
                    matches!(error, cma_sandbox_contract::error::AdapterError::Unavailable(_)),
                    "expected Unavailable, got {error:?}"
                );
            }
            Mode::WrongReceipt
            | Mode::ReplacedPod
            | Mode::ChangedSpec
            | Mode::ChangedAnnotation => {
                assert!(
                    matches!(error, cma_sandbox_contract::error::AdapterError::Rejected(_)),
                    "expected Rejected, got {error:?}"
                );
            }
            _ => unreachable!(),
        }
        assert!(!error
            .to_string()
            .contains(&request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"]));
        assert_eq!(fixture.executions.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn staging_startup_confirmation_refuses_foreign_receipt_before_provider_reads() {
    let fixture = Fixture::start(Mode::Success).await;
    let request = fixture.request();
    let mut foreign = RuntimeBootstrapReceipt::for_request(&request).unwrap();
    foreign.pod_uid = "different-pod".into();
    let result = fixture.client.confirm_staging_startup_failure(
        &RuntimeHandle("agent-sandbox:claimed:sandbox-uid".into()),
        &binding(),
        request,
        &foreign,
    ).await;
    assert!(matches!(
        result,
        Err(crate::AdapterError::Rejected(detail)) if detail == "runtime pool assignment is invalid"
    ));
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.executions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn exec_requires_matching_local_and_kubernetes_authority_before_sending_credentials() {
    let fixture = Fixture::start(Mode::Success).await;
    let original = fixture.request();
    for field in [
        "pod_uid",
        "CHRONO_RUNTIME_CONTROL_TOKEN",
        "CHRONO_SANDBOX_ID",
        "CHRONO_RUNTIME_GENERATION",
        "CHRONO_RUNTIME_HOME_IDENTITY",
    ] {
        let mut request = original.clone();
        if field == "pod_uid" {
            request.pod_uid = "another-pod".into();
        } else {
            request
                .environment
                .get_mut(field)
                .unwrap()
                .replace_range(..1, "3");
        }
        assert!(fixture.assign(&request).await.is_err());
        assert_eq!(fixture.executions.load(Ordering::SeqCst), 0);
    }
}

fn kube_status(
    status: &str,
    reason: Option<&str>,
    exit_code: Option<i32>,
    message: Option<&str>,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("apiVersion".into(), json!("v1"));
    map.insert("kind".into(), json!("Status"));
    map.insert("status".into(), json!(status));
    if let Some(reason) = reason {
        map.insert("reason".into(), json!(reason));
    }
    if let Some(message) = message {
        map.insert("message".into(), json!(message));
    }
    if let Some(code) = exit_code {
        map.insert(
            "details".into(),
            json!({"causes": [{"reason": "ExitCode", "message": code.to_string()}]}),
        );
    }
    Value::Object(map)
}

struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogCapture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn exec_maps_permanent_nonzero_refusal_to_rejected_and_emits_structured_warn() {
    let fixture = Fixture::start(Mode::PermanentRefusal {
        exit_code: 1,
        stderr: "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        early_exit: false,
    })
    .await;
    let request = fixture.request();
    let token = request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"].clone();
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || LogCapture(sink.clone()))
        .finish();
    let error = fixture
        .assign(&request)
        .with_subscriber(subscriber)
        .await
        .unwrap_err();
    let cma_sandbox_contract::error::AdapterError::Rejected(message) = error else {
        panic!("expected permanent refusal to return Rejected, got {error:?}");
    };
    assert!(message.contains("pod=claimed"), "{message}");
    assert!(message.contains("pod_uid=original-pod"), "{message}");
    assert!(message.contains("exit_code=1"), "{message}");
    assert!(message.contains("injected_bad_handshake"), "{message}");
    assert!(!message.contains(&token), "{message}");
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert_eq!(
        log.matches("runtime assignment command failed").count(),
        1,
        "{log}"
    );
    assert!(log.contains("pod_name=claimed"), "{log}");
    assert!(log.contains("pod_uid=original-pod"), "{log}");
    assert!(log.contains("sandbox_id=logical-sandbox"), "{log}");
    assert!(log.contains("exit_code=Some(1)"), "{log}");
    assert!(log.contains("injected_bad_handshake"), "{log}");
    assert!(!log.contains(&token), "{log}");

    for (label, exit_code, stderr, expected_token) in [
        (
            "layer4_runtime_explicit_refusal",
            2,
            "{\"error\":\"runtime_assignment_rejected\",\"refusal\":true}\n2026-12-06T09:15:00Z ERROR layer4_runtime: runtime supervisor stopped error=runtime assignment was rejected\n",
            "runtime_assignment_rejected",
        ),
        (
            "class_refused",
            1,
            "{\"error\":\"policy_denied\",\"class\":\"refused\"}\n",
            "policy_denied",
        ),
    ] {
        let fixture = Fixture::start(Mode::PermanentRefusal {
            exit_code,
            stderr,
            early_exit: false,
        })
        .await;
        let request = fixture.request();
        let error = fixture.assign(&request).await.unwrap_err();
        let cma_sandbox_contract::error::AdapterError::Rejected(message) = error else {
            panic!("case {label} expected Rejected, got {error:?}");
        };
        assert!(message.contains(&format!("exit_code={exit_code}")), "{message}");
        assert!(message.contains(expected_token), "{message}");
    }
}

#[tokio::test]
async fn exec_redacts_control_token_and_custom_secret_env_values_on_refusal() {
    let custom_secret = "sample-value";
    let quoted_secret = "fixture-\"quoted\"-secret-42";

    let echo_fixture = Fixture::start(Mode::PermanentRefusalEchoPayload).await;
    let mut request = echo_fixture.request();
    request
        .environment
        .insert("CUSTOM_SECRET".into(), custom_secret.into());
    request
        .environment
        .insert("QUOTED_SECRET".into(), quoted_secret.into());
    let token = request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"].clone();
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || LogCapture(sink.clone()))
        .finish();
    let error = echo_fixture
        .assign(&request)
        .with_subscriber(subscriber)
        .await
        .unwrap_err();
    let cma_sandbox_contract::error::AdapterError::Rejected(message) = error else {
        panic!("expected Rejected for echoed payload refusal, got {error:?}");
    };
    assert!(message.contains("detail=<redacted>"), "{message}");
    assert!(!message.contains(&token), "{message}");
    assert!(!message.contains(custom_secret), "{message}");
    assert!(!message.contains(quoted_secret), "{message}");
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert!(!log.contains(&token), "{log}");
    assert!(!log.contains(custom_secret), "{log}");
    assert!(!log.contains(quoted_secret), "{log}");

    let custom_fixture = Fixture::start(Mode::PermanentRefusal {
        exit_code: 1,
        stderr: "{\"error\":\"handshake rejected: sample-value and fixture-\\\"quoted\\\"-secret-42\",\"contract\":\"invalid\"}\n",
        early_exit: false,
    })
    .await;
    let error = custom_fixture.assign(&request).await.unwrap_err();
    let cma_sandbox_contract::error::AdapterError::Rejected(message) = error else {
        panic!("expected Rejected for custom secret stderr refusal, got {error:?}");
    };
    assert!(!message.contains(custom_secret), "{message}");
    assert!(!message.contains(quoted_secret), "{message}");
    assert!(!message.contains("quoted"), "{message}");
    assert!(message.contains("[REDACTED]"), "{message}");

    let long_utf8 = format!("{}\n\t{}", "é".repeat(300), custom_secret);
    let sanitized = sanitize_assignment_output(long_utf8.as_bytes(), &request);
    assert!(
        sanitized.len() <= REFUSAL_DETAIL_LIMIT,
        "{}",
        sanitized.len()
    );
    assert!(sanitized.ends_with("..."), "{sanitized}");
    assert!(!sanitized.contains(custom_secret), "{sanitized}");
}

#[tokio::test]
async fn exec_drains_stderr_and_returns_rejected_on_early_exit_before_stdin_finishes() {
    let fixture = Fixture::start(Mode::PermanentRefusal {
        exit_code: 2,
        stderr: "{\"error\":\"early_refusal_before_stdin_eof\",\"contract\":\"invalid\"}\n",
        early_exit: true,
    })
    .await;
    let mut request = fixture.request();
    request
        .environment
        .insert("EXTRA_PADDING".into(), "p".repeat(16 * 1024));
    let error = fixture.assign(&request).await.unwrap_err();
    let cma_sandbox_contract::error::AdapterError::Rejected(message) = error else {
        panic!("expected Rejected on early exit with refusal stderr, got {error:?}");
    };
    assert!(message.contains("exit_code=2"), "{message}");
    assert!(
        message.contains("early_refusal_before_stdin_eof"),
        "{message}"
    );
    assert_eq!(fixture.executions.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn exec_keeps_transient_failures_unavailable_and_succeeds_on_retry() {
    let cases: Vec<(
        &str,
        Option<(&'static str, Option<&'static str>, Option<i32>)>,
        &'static str,
    )> = vec![
        ("missing_status", None, "connection reset"),
        (
            "internal_error_even_with_typed_json",
            Some(("Failure", Some("InternalError"), Some(1))),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        ),
        (
            "reason_none_even_with_typed_json",
            Some(("Failure", None, Some(1))),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        ),
        (
            "missing_exit_code_even_with_typed_json",
            Some(("Failure", Some("NonZeroExitCode"), None)),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        ),
        (
            "sigkill_137_even_with_typed_json",
            Some(("Failure", Some("NonZeroExitCode"), Some(137))),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        ),
        (
            "sigterm_143_even_with_typed_json",
            Some(("Failure", Some("NonZeroExitCode"), Some(143))),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n",
        ),
        (
            "lost_receipt_stdout_write_plain",
            Some(("Failure", Some("NonZeroExitCode"), Some(2))),
            "cannot write runtime assignment receipt\n",
        ),
        (
            "lost_receipt_stdout_write_tracing",
            Some(("Failure", Some("NonZeroExitCode"), Some(2))),
            "2026-12-06T09:15:00Z ERROR layer4_runtime: runtime supervisor stopped error=cannot write runtime assignment receipt\n",
        ),
        (
            "plain_unknown_exit_2",
            Some(("Failure", Some("NonZeroExitCode"), Some(2))),
            "unexpected plain text failure\n",
        ),
        (
            "empty_stderr_exit_1",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "",
        ),
        (
            "truncated_json",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"",
        ),
        (
            "malformed_json",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "{not json}\n",
        ),
        (
            "untyped_json_error",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "{\"error\":\"transient_failure\"}\n",
        ),
        (
            "empty_error_field",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "{\"error\":\"   \",\"contract\":\"invalid\"}\n",
        ),
        (
            "refusal_false_veto",
            Some(("Failure", Some("NonZeroExitCode"), Some(1))),
            "{\"error\":\"transient\",\"contract\":\"invalid\",\"refusal\":false}\n",
        ),
        (
            "socket_unavailable",
            Some(("Failure", Some("NonZeroExitCode"), Some(2))),
            "runtime assignment socket is unavailable\n",
        ),
        (
            "assignment_timed_out",
            Some(("Failure", Some("NonZeroExitCode"), Some(2))),
            "runtime assignment timed out\n",
        ),
    ];
    for (label, status, stderr) in cases {
        let fixture = Fixture::start(Mode::TransientOnceThenSuccess { status, stderr }).await;
        let request = fixture.request();
        let error = fixture.assign(&request).await.unwrap_err();
        assert!(
            matches!(error, cma_sandbox_contract::error::AdapterError::Unavailable(_)),
            "case {label} must remain Unavailable, got {error:?}"
        );
        fixture
            .assign(&request)
            .await
            .unwrap_or_else(|err| panic!("case {label} must succeed on retry, got {err:?}"))
            .validate_for(&request)
            .unwrap();
        assert_eq!(fixture.executions.load(Ordering::SeqCst), 2, "{label}");
    }
}

#[test]
fn parse_typed_assignment_refusal_accepts_only_positive_bounded_refusals() {
    assert_eq!(
        parse_typed_assignment_refusal(
            b"{\"error\":\"injected_bad_handshake\",\"contract\":\"invalid\"}\n"
        ),
        Some(TypedAssignmentRefusal::InvalidContract)
    );
    assert_eq!(
        parse_typed_assignment_refusal(
            b"{\"error\":\"runtime_assignment_rejected\",\"refusal\":true}\n2026-12-06T09:15:00Z ERROR layer4_runtime: runtime supervisor stopped error=runtime assignment was rejected\n"
        ),
        Some(TypedAssignmentRefusal::ExplicitRefusal)
    );
    assert_eq!(
        parse_typed_assignment_refusal(b"{\"error\":\"policy_denied\",\"class\":\"refused\"}\n"),
        Some(TypedAssignmentRefusal::RefusedClass)
    );
    let non_refusals: &[&[u8]] = &[
        b"",
        b"cannot write runtime assignment receipt\n",
        b"2026-12-06T09:15:00Z ERROR layer4_runtime: runtime supervisor stopped error=cannot write runtime assignment receipt\n",
        b"ERROR layer4_runtime: {\"error\":\"inline\",\"contract\":\"invalid\"}\n",
        b"{\"error\":\"injected_bad_handshake\"}\n",
        b"{\"error\":\"\",\"contract\":\"invalid\"}\n",
        b"{\"error\":\"x\",\"contract\":\"valid\"}\n",
        b"{\"error\":\"x\",\"refusal\":false}\n",
        b"{\"error\":\"x\",\"contract\":\"invalid\",\"refusal\":false}\n",
        b"{\"error\":\"x\",\"class\":\"transient\"}\n",
        b"{\"error\":\"x\",\"contract\":\"invalid\"",
        b"{\"version\":1,\"pod_uid\":\"original-pod\",\"environment\":{}}\n",
        &[0xff, 0xfe],
    ];
    for &raw in non_refusals {
        assert_eq!(parse_typed_assignment_refusal(raw), None);
    }
    let oversized = format!(
        "{{\"error\":\"{}\",\"contract\":\"invalid\"}}",
        "a".repeat(STDERR_LIMIT)
    );
    assert_eq!(parse_typed_assignment_refusal(oversized.as_bytes()), None);
}

#[tokio::test]
async fn exec_maps_oversized_stderr_to_unavailable_with_warn_and_succeeds_on_retry() {
    for (label, typed_refusal_json, success_status) in [
        ("oversized_typed_refusal_json_on_failure", true, false),
        ("oversized_plain_stderr_on_failure", false, false),
        ("oversized_plain_stderr_on_success", false, true),
    ] {
        let fixture = Fixture::start(Mode::OversizedStderrOnceThenSuccess {
            typed_refusal_json,
            success_status,
        })
        .await;
        let request = fixture.request();
        let token = request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"].clone();
        let output = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || LogCapture(sink.clone()))
            .finish();
        let error = fixture
            .assign(&request)
            .with_subscriber(subscriber)
            .await
            .unwrap_err();
        assert!(
            matches!(error, cma_sandbox_contract::error::AdapterError::Unavailable(_)),
            "case {label} must return Unavailable, got {error:?}"
        );
        assert!(!error.to_string().contains(&token), "{label}: {error}");
        let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert_eq!(
            log.matches("runtime assignment output exceeded bound")
                .count(),
            1,
            "{label}: {log}"
        );
        assert!(log.contains("pod_name=claimed"), "{label}: {log}");
        assert!(log.contains("pod_uid=original-pod"), "{label}: {log}");
        assert!(log.contains("sandbox_id=logical-sandbox"), "{label}: {log}");
        assert!(log.contains("stream=stderr"), "{label}: {log}");
        assert!(
            log.contains(&format!("limit={STDERR_LIMIT}")),
            "{label}: {log}"
        );
        assert!(!log.contains(&token), "{label}: {log}");
        fixture
            .assign(&request)
            .await
            .unwrap_or_else(|err| panic!("case {label} must succeed on retry, got {err:?}"))
            .validate_for(&request)
            .unwrap();
        assert_eq!(fixture.executions.load(Ordering::SeqCst), 2, "{label}");
    }
}

#[tokio::test]
async fn exec_maps_success_with_empty_or_undecodable_stdout_to_unavailable_and_succeeds_on_retry() {
    let cases: [(&str, &'static [u8]); 4] = [
        ("empty_stdout", b""),
        (
            "truncated_json_stdout",
            b"{\"version\":1,\"pod_uid\":\"original-pod\"",
        ),
        ("malformed_json_stdout", b"{not json}\n"),
        ("non_receipt_json_stdout", b"{\"error\":\"unexpected\"}\n"),
    ];
    for (label, bad_stdout) in cases {
        let fixture =
            Fixture::start(Mode::SuccessBadStdoutOnceThenSuccess { stdout: bad_stdout }).await;
        let request = fixture.request();
        let token = request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"].clone();
        let output = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || LogCapture(sink.clone()))
            .finish();
        let error = fixture
            .assign(&request)
            .with_subscriber(subscriber)
            .await
            .unwrap_err();
        assert!(
            matches!(error, cma_sandbox_contract::error::AdapterError::Unavailable(_)),
            "case {label} must return Unavailable, got {error:?}"
        );
        assert!(!error.to_string().contains(&token), "{label}: {error}");
        let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert_eq!(
            log.matches("runtime assignment receipt could not be decoded")
                .count(),
            1,
            "{label}: {log}"
        );
        assert!(log.contains("pod_name=claimed"), "{label}: {log}");
        assert!(log.contains("pod_uid=original-pod"), "{label}: {log}");
        assert!(log.contains("sandbox_id=logical-sandbox"), "{label}: {log}");
        assert!(
            log.contains(&format!("stdout_len={}", bad_stdout.len())),
            "{label}: {log}"
        );
        assert!(!log.contains(&token), "{label}: {log}");
        fixture
            .assign(&request)
            .await
            .unwrap_or_else(|err| panic!("case {label} must succeed on retry, got {err:?}"))
            .validate_for(&request)
            .unwrap();
        assert_eq!(fixture.executions.load(Ordering::SeqCst), 2, "{label}");
    }
}
