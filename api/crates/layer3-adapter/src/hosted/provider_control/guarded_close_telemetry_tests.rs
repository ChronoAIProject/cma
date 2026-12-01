use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use crate::agent_sandbox::PodBinding;
use crate::wire::{
    AgentCloseReceipt, AgentProcessCloseProof, FencedReceipt, FencedRequest, WireFailure,
    WireOperation,
};
use crate::{
    AgentCloseRequest, AgentRestartRuntime, AgentSlot, RuntimeHandle, RuntimeStatusRequest,
};

use super::super::decode_native_control_reply;
use super::{sha256, RequestFrame, ResponseFrame, RuntimeEndpoint};

const AGENT: &str = "agt_fixture";
const SANDBOX: &str = "sbx_fixture";
const BOOT: &str = "fixture-boot";
const POD: &str = "fixture-pod";
const CLOSE_ID: &str = "agent:agt_fixture:close:v1";
const TOKEN: &str = "fixture-control-token";
const DETAIL: &str = "fixture-private-detail";

fn close() -> AgentCloseRequest {
    AgentCloseRequest::new(CLOSE_ID, AgentSlot::new(AGENT))
}

fn guarded() -> RequestFrame {
    RequestFrame::CloseConfirmedAgentOpen(FencedRequest::new(
        10,
        AgentProcessCloseProof {
            runtime: AgentRestartRuntime {
                runtime: RuntimeStatusRequest {
                    sandbox_id: SANDBOX.into(),
                    generation: 3,
                    home_identity: "fixture-home".into(),
                },
                boot_id: BOOT.into(),
            },
            close: close(),
            open_request_sha256: "a".repeat(64),
            worktree_path: "/home/cma/fixture".into(),
        },
    ))
}

fn receipt(fence: u64) -> FencedReceipt<AgentCloseReceipt> {
    FencedReceipt::new(
        fence,
        AgentCloseReceipt {
            operation_id: CLOSE_ID.into(),
            request_sha256: close().request_sha256,
            agent_id: AgentSlot::new(AGENT),
        },
    )
}

fn failure(operation: WireOperation, code: &str, retryable: bool) -> ResponseFrame {
    ResponseFrame::Failure(WireFailure {
        operation,
        code: code.into(),
        detail: format!("{DETAIL} {TOKEN}"),
        retryable,
    })
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn capture(
    request: &RequestFrame,
    status: http::StatusCode,
    response: &ResponseFrame,
) -> (crate::Result<ResponseFrame>, String) {
    let endpoint = RuntimeEndpoint::parse("http://localhost", "localhost")
        .unwrap()
        .with_native_binding(
            RuntimeHandle("fixture-handle".into()),
            PodBinding {
                sandbox_name: "fixture-sandbox".into(),
                sandbox_uid: "fixture-sandbox-uid".into(),
                pod_name: "fixture-pod-name".into(),
                pod_uid: POD.into(),
                pod_ip: std::net::Ipv4Addr::LOCALHOST.into(),
                runtime_container_id: None,
                runtime_restart_count: None,
            },
        );
    let bytes = serde_json::to_vec(response).unwrap();
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    let result = tracing::subscriber::with_default(subscriber, || {
        decode_native_control_reply(&endpoint, request, status, &bytes, TOKEN)
    });
    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    (result, log)
}

fn assert_correlated_fields(log: &str) {
    assert_eq!(log.lines().count(), 1, "{log}");
    for field in [
        "guarded Agent Close response".into(),
        "operation=\"close_confirmed_agent_open\"".into(),
        "request_fence=10".into(),
        "runtime_generation=3".into(),
        format!("agent_id_sha256={}", sha256(AGENT)),
        format!("sandbox_id_sha256={}", sha256(SANDBOX)),
        format!("runtime_boot_id_sha256={}", sha256(BOOT)),
        format!("close_operation_id_sha256={}", sha256(CLOSE_ID)),
        format!("close_request_sha256=\"{}\"", close().request_sha256),
        format!("runtime_pod_uid={POD}"),
    ] {
        assert!(log.contains(&field), "missing {field} in {log}");
    }
    for private in [AGENT, SANDBOX, BOOT, CLOSE_ID, TOKEN, DETAIL] {
        assert!(!log.contains(private), "{log}");
    }
}

#[test]
fn matching_guarded_receipt_records_its_fence() {
    let response = ResponseFrame::CloseConfirmedAgentOpen(receipt(10));
    let (result, log) = capture(&guarded(), http::StatusCode::OK, &response);
    assert_eq!(result.unwrap(), response);
    assert_correlated_fields(&log);
    assert!(log.contains("response_tag=\"close_confirmed_agent_open\""));
    assert!(log.contains("receipt_fence=10"));
    assert!(!log.contains("code="));
}

#[test]
fn matching_guarded_failure_records_only_bounded_codes_and_retryability() {
    for (wire_code, logged_code, retryable) in [
        (
            "agent_process_close_unproved",
            "agent_process_close_unproved",
            false,
        ),
        ("fixture-untrusted-code", "other", true),
    ] {
        let response = failure(WireOperation::CloseConfirmedAgentOpen, wire_code, retryable);
        let (result, log) = capture(&guarded(), http::StatusCode::OK, &response);
        let sanitized = result.unwrap();
        assert_eq!(sanitized.failure().unwrap().code, wire_code);
        assert_eq!(
            sanitized.failure().unwrap().detail,
            format!("{DETAIL} [redacted]")
        );
        assert_correlated_fields(&log);
        assert!(log.contains("response_tag=\"failure\""));
        assert!(log.contains(&format!("code=\"{logged_code}\"")));
        assert!(log.contains(&format!("retryable={retryable}")));
        assert!(!log.contains("receipt_fence"));
        assert!(!log.contains("fixture-untrusted-code"));
    }
}

#[test]
fn uncorrelated_and_unavailable_replies_do_not_record_a_guarded_decision() {
    for (response, status) in [
        (
            ResponseFrame::CloseConfirmedAgentOpen(receipt(9)),
            http::StatusCode::OK,
        ),
        (
            failure(
                WireOperation::CloseAgent,
                "agent_process_close_unproved",
                false,
            ),
            http::StatusCode::OK,
        ),
        (
            ResponseFrame::CloseConfirmedAgentOpen(receipt(10)),
            http::StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let (result, log) = capture(&guarded(), status, &response);
        assert!(result.is_err());
        assert!(log.is_empty(), "{log}");
    }
}

#[test]
fn ordinary_close_does_not_record_a_guarded_decision() {
    let request = RequestFrame::CloseAgent(FencedRequest::new(10, close()));
    let response = ResponseFrame::CloseAgent(receipt(10));
    let (result, log) = capture(&request, http::StatusCode::OK, &response);
    assert_eq!(result.unwrap(), response);
    assert!(log.is_empty(), "{log}");
}
