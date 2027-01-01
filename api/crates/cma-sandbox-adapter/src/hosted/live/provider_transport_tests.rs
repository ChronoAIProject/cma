use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;

use super::*;
use crate::hosted::live::{HostedControlTransport, HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{ControlRequest, ControlResponse, StopAgentPayload, StopAgentReceipt};
use crate::wire::{FencedReceipt, FencedRequest, ResponseFrame};
use crate::{AgentSlot, ResourceReading};

#[path = "provider_transport_agent_sandbox_tests.rs"]
mod agent_sandbox;
#[path = "provider_attachment_order_tests.rs"]
mod attachment_order;
#[path = "provider_transport_history_tests.rs"]
mod history;
#[path = "provider_transport_observability_tests.rs"]
mod observability;
#[path = "provider_ownership_tests.rs"]
mod ownership;
#[path = "provider_ownership_renewal_tests.rs"]
mod ownership_renewal;
#[path = "provider_transport_restore_tests.rs"]
mod restore;
#[path = "provider_transport_retirement_tests.rs"]
mod retirement;

pub(super) async fn listener() -> tokio::net::TcpListener {
    tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("HTTP fixture binds")
}

fn http_response(status: &str, headers: &[(&str, String)], body: &[u8]) -> Vec<u8> {
    let mut response = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (name, value) in headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    let mut response = response.into_bytes();
    response.extend_from_slice(body);
    response
}

pub(super) fn json_response(value: &impl serde::Serialize) -> Vec<u8> {
    let body = serde_json::to_vec(value).expect("fixture JSON serializes");
    http_response(
        "200 OK",
        &[
            ("Content-Type", "application/json".into()),
            ("Content-Length", body.len().to_string()),
        ],
        &body,
    )
}

pub(super) fn spawn_http(
    listener: tokio::net::TcpListener,
    response: Vec<u8>,
) -> tokio::task::JoinHandle<Vec<u8>> {
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("HTTP fixture accepts");
        let request = read_request(&mut stream).await;
        stream
            .write_all(&response)
            .await
            .expect("HTTP fixture writes");
        stream.shutdown().await.expect("HTTP fixture closes");
        request
    })
}

pub(super) async fn read_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let header_end = loop {
        let mut chunk = [0_u8; 1_024];
        let read = stream.read(&mut chunk).await.expect("HTTP fixture reads");
        assert!(read > 0, "client closed before headers completed");
        request.extend_from_slice(&chunk[..read]);
        if let Some(index) = request.windows(4).position(|part| part == b"\r\n\r\n") {
            break index + 4;
        }
    };
    let headers = String::from_utf8_lossy(&request[..header_end]);
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().expect("content length"))
        })
        .unwrap_or_default();
    while request.len() < header_end + content_length {
        let mut chunk = [0_u8; 1_024];
        let read = stream
            .read(&mut chunk)
            .await
            .expect("HTTP fixture reads body");
        assert!(read > 0, "client closed before body completed");
        request.extend_from_slice(&chunk[..read]);
    }
    request
}

async fn transport_fixture(
    runtime_response: Vec<u8>,
) -> (
    ProviderHostedControlTransport,
    tokio::task::JoinHandle<Vec<u8>>,
    tokio::task::JoinHandle<Vec<u8>>,
) {
    let runtime = listener().await;
    let runtime_address = runtime.local_addr().expect("runtime address");
    let provider = listener().await;
    let provider_address = provider.local_addr().expect("provider address");
    let endpoint = serde_json::json!({
        "endpoint": format!("{runtime_address}/proxy/3001"),
    });
    let provider_task = spawn_http(provider, json_response(&endpoint));
    let runtime_task = spawn_http(runtime, runtime_response);
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{provider_address}"),
        "provider-secret",
    ))
    .expect("transport builds");
    (transport, provider_task, runtime_task)
}

pub(super) fn request_text(request: Vec<u8>) -> String {
    String::from_utf8(request).expect("fixture request is text")
}

#[test]
fn v4_supervisor_failure_literal_decodes_as_a_conflict() {
    let literal = br#"{"t":"failure","code":"mutation_authority_conflict","detail":"conflict","retryable":false}"#;
    assert_eq!(
        crate::hosted::live::provider_http::decode_mutation_failure(
            http::StatusCode::BAD_REQUEST,
            literal,
            false,
            None,
        ),
        Some(AdapterError::OperationIdentityConflict(
            "mutation_authority_conflict".into()
        )),
    );
}

#[tokio::test]
async fn v4_open_notice_posts_to_the_literal_path_after_ownership_confirmation() {
    exchange_open_notice(None).await;
}

#[tokio::test]
async fn v4_open_notice_refuses_a_different_receipt_operation() {
    exchange_open_notice(Some("another-operation")).await;
}

async fn exchange_open_notice(other_operation: Option<&str>) {
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};
    use crate::wire::v4::{ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt};

    let runtime = listener().await;
    let endpoint =
        serde_json::json!({"endpoint":format!("{}/proxy", runtime.local_addr().unwrap())});
    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_provider(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "synthetic-only",
    ))
    .unwrap();
    let discovery = spawn_http(provider, json_response(&endpoint));
    let handle = RuntimeHandle::new("runtime-1");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let (open, _) = super::open::open_fixture();
    let request = FencedRequest::new_v4(
        open.authority_fence,
        ReadOpenAgentNoticePayload {
            rt_op_id: open.request.rt_op_id.clone(),
            slot: open.request.resources.agent_id,
        },
        open.provenance.unwrap(),
    );
    let receipt = FencedReceipt::new(
        open.authority_fence,
        ReadOpenAgentNoticeReceipt {
            rt_op_id: other_operation
                .map(str::to_owned)
                .unwrap_or(open.request.rt_op_id),
            notice: None,
        },
    );
    let authority = TestAuthority::new(7);
    let owner = authority.owner();
    let replies = [
        (
            "POST /proxy/runtime/agents/agent-1/manager-ownership/challenge ",
            json_response(&serde_json::json!({
                "protocol": 1, "nonce": uuid::Uuid::new_v4(), "valid_for_ms": 10000,
            })),
        ),
        (
            "POST /proxy/runtime/agents/agent-1/manager-ownership/confirm ",
            json_response(&serde_json::json!({
                "protocol": 1, "owner": owner,
            })),
        ),
        (
            "POST /proxy/runtime/agents/open-notice ",
            json_response(&receipt),
        ),
    ];
    let server = async {
        for (prefix, reply) in replies {
            let (mut socket, _) = runtime.accept().await.unwrap();
            let request = request_text(read_request(&mut socket).await);
            assert!(request.starts_with(prefix), "expected {prefix}");
            socket.write_all(&reply).await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        let (response, ()) = tokio::join!(
            scope(
                authority,
                transport.read_open_agent_notice(&handle, &request)
            ),
            server
        );
        if other_operation.is_some() {
            assert_eq!(
                response,
                Err(AdapterError::Rejected(
                    "Open notice has a different operation".into()
                ))
            );
        } else {
            assert_eq!(response.unwrap(), receipt);
        }
        discovery.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn v4_open_notice_denies_authority_and_binding_mismatches_before_discovery() {
    use crate::owner_protocol::{scope, test_support::TestAuthority};
    use crate::wire::v4::ReadOpenAgentNoticePayload;
    use futures_util::FutureExt as _;

    let provider = listener().await;
    let transport = ProviderHostedControlTransport::for_retained_provider(SandboxClient::new(
        format!("http://{}", provider.local_addr().unwrap()),
        "synthetic-only",
    ))
    .unwrap();
    let unbound = RuntimeHandle::new("unbound");
    let bound = RuntimeHandle::new("bound");
    transport
        .bind_runtime(&bound, "different-sandbox")
        .await
        .unwrap();
    let (open, _) = super::open::open_fixture();
    let request = FencedRequest::new_v4(
        open.authority_fence,
        ReadOpenAgentNoticePayload {
            rt_op_id: open.request.rt_op_id,
            slot: open.request.resources.agent_id,
        },
        open.provenance.unwrap(),
    );
    let mut missing_provenance = request.clone();
    missing_provenance.provenance = None;
    let mut other_agent = request.clone();
    other_agent.request.slot = AgentSlot::new("another-agent");
    let authority = TestAuthority::new(7);

    tokio::time::timeout(Duration::from_secs(2), async {
        assert_eq!(
            transport.read_open_agent_notice(&unbound, &request).await,
            Err(AdapterError::AccessRevoked)
        );
        for (handle, request) in [
            (&unbound, &missing_provenance),
            (&unbound, &other_agent),
            (&bound, &request),
        ] {
            assert_eq!(
                scope(
                    authority.clone(),
                    transport.read_open_agent_notice(handle, request)
                )
                .await,
                Err(AdapterError::AccessRevoked)
            );
        }
    })
    .await
    .unwrap();
    assert!(provider.accept().now_or_never().is_none());
}

#[tokio::test]
async fn v4_stale_turn_calls_select_the_literal_action_paths() {
    use crate::owner_protocol::{scope, test_support::TestAuthority};
    use crate::stale_turn::{
        stop_fixture::hosted_transport, StaleTurnProducer, StaleTurnTarget, MAX_SEAL_BYTES,
    };
    use crate::wire::v4::StaleTurnStopRequest;

    let runtime = listener().await;
    let (transport, relay, _) = hosted_transport(runtime.local_addr().unwrap()).await;
    let handle = RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid");
    transport
        .bind_runtime(&handle, "sandbox-test")
        .await
        .unwrap();
    let request = StaleTurnStopRequest {
        rt_op_id: "c".repeat(64),
        target: StaleTurnTarget {
            sandbox_id: "sandbox-test".into(),
            slot: AgentSlot::new("agent-1"),
            runtime: handle,
            runtime_boot: "a".repeat(32),
            runtime_generation: 1,
            conversation_id: "conversation".into(),
            conversation_generation: 1,
            command_id: "command".into(),
            operation_sequence: 10,
            turn_sequence: 11,
            writer_epoch: 3,
            stream_id: Some(uuid::Uuid::from_u128(1).to_string()),
        },
    };
    // Exercise the production action selection even when the peer refuses
    // the operation or the relay fixture deliberately drops the stop reply.
    let calls = scope(TestAuthority::new(3), async {
        assert!(transport
            .decline_unwritten(&request, MAX_SEAL_BYTES)
            .await
            .is_err());
        assert!(transport.request_stale_turn_stop(&request).await.is_err());
        assert!(transport
            .observe_stale_turn_seal(&request.target, MAX_SEAL_BYTES)
            .await
            .is_err());
    });
    let server = async {
        for prefix in [
            "POST /runtime/agents/agent-1/stale-turn/decline ",
            "POST /runtime/agents/agent-1/stale-turn/stop ",
            "POST /runtime/agents/agent-1/stale-turn/observe ",
        ] {
            let (mut socket, _) = runtime.accept().await.unwrap();
            let request = request_text(read_request(&mut socket).await);
            assert!(request.starts_with(prefix), "expected {prefix}");
            socket
                .write_all(&http_response(
                    "501 Not Implemented",
                    &[("Content-Length", "0".into())],
                    &[],
                ))
                .await
                .unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        tokio::join!(calls, server)
    })
    .await
    .unwrap();
    relay.abort();
}

#[tokio::test]
async fn v4_sandbox_watermark_uses_literal_proxy_path() {
    // An older supervisor can lack this endpoint. Capture the actual POST
    // before the client maps that response to an unsupported capability.
    let response = http_response("404 Not Found", &[("Content-Length", "0".into())], &[]);
    let (transport, provider, runtime) = transport_fixture(response).await;
    let result = transport
        .read_sandbox_owner_watermark(
            &RuntimeHandle::new("runtime-1"),
            &restore::retained_provenance().runtime,
        )
        .await;
    assert!(matches!(result, Err(AdapterError::Unsupported(_))));
    provider.await.unwrap();
    let request = request_text(runtime.await.unwrap());
    assert!(request.starts_with("POST /proxy/3001/runtime/manager-ownership/watermark "));
}

#[tokio::test]
async fn fenced_stop_uses_provider_proxy_prefix_and_header_authentication() {
    let stop = FencedRequest::new_v4(
        7,
        StopAgentPayload {
            rt_op_id: "a".repeat(64),
            slot: AgentSlot::new("agent-a"),
        },
        restore::retained_provenance(),
    );
    let receipt = FencedReceipt::new(
        7,
        StopAgentReceipt {
            rt_op_id: stop.request.rt_op_id.clone(),
            slot: stop.request.slot.clone(),
            live_processes: 0,
        },
    );
    let (transport, provider, runtime) =
        transport_fixture(json_response(&ControlResponse::StopAgent(receipt.clone()))).await;
    let handle = RuntimeHandle::new("runtime-1");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();

    let actual = transport
        .exchange_mutation(&handle, &HostedMutation::Stop(stop.clone()))
        .await
        .expect("fenced Stop succeeds");
    assert_eq!(actual, HostedMutationReceipt::Stop(receipt));

    let provider = request_text(provider.await.expect("provider fixture completes"));
    assert!(provider
        .starts_with("GET /v1/sandboxes/runtime-1/endpoints/9090?use_server_proxy=true HTTP/1.1"));
    assert!(provider
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: provider-secret"));

    let runtime = request_text(runtime.await.expect("runtime fixture completes"));
    assert!(runtime.starts_with("POST /proxy/3001/runtime/control HTTP/1.1"));
    assert!(runtime
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: provider-secret"));
    let body = runtime.split_once("\r\n\r\n").expect("control body").1;
    assert_eq!(
        serde_json::from_str::<ControlRequest>(body).unwrap(),
        ControlRequest::StopAgent(stop)
    );
}

#[tokio::test]
async fn runtime_control_redirects_are_not_followed_or_given_authentication() {
    let redirect_target = listener().await;
    let redirect_address = redirect_target
        .local_addr()
        .expect("redirect target address");
    let redirect = http_response(
        "302 Found",
        &[
            ("Location", format!("http://{redirect_address}/stolen")),
            ("Content-Length", "0".into()),
        ],
        &[],
    );
    let (transport, provider, runtime) = transport_fixture(redirect).await;

    let error = transport
        .exchange(&RuntimeHandle::new("runtime-1"), RequestFrame::Resources)
        .await
        .expect_err("runtime redirect is refused");
    assert!(matches!(error, AdapterError::Rejected(detail) if detail.contains("302")));
    provider.await.expect("provider fixture completes");
    let runtime = request_text(runtime.await.expect("runtime fixture completes"));
    assert!(runtime
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: provider-secret"));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), redirect_target.accept())
            .await
            .is_err(),
        "runtime redirect target unexpectedly received the credential"
    );
}

#[tokio::test]
async fn runtime_control_responses_are_bounded_before_allocation() {
    let oversized = http_response(
        "200 OK",
        &[("Content-Length", (384_u64 * 1024 * 1024 + 1).to_string())],
        &[],
    );
    let (transport, provider, runtime) = transport_fixture(oversized).await;

    let error = transport
        .exchange(&RuntimeHandle::new("runtime-1"), RequestFrame::Resources)
        .await
        .expect_err("oversized runtime response is refused");
    assert!(matches!(error, AdapterError::Rejected(detail) if detail.contains("size limit")));
    provider.await.expect("provider fixture completes");
    runtime.await.expect("runtime fixture completes");
}

#[tokio::test]
async fn runtime_binding_keeps_the_accepted_sandbox_after_refusing_a_rebind() {
    let provider = listener().await;
    let provider_address = provider.local_addr().expect("provider address");
    drop(provider);
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{provider_address}"),
        "provider-secret",
    ))
    .expect("transport builds");
    let handle = RuntimeHandle::new("runtime-1");

    transport
        .bind_runtime(&handle, "sandbox-a")
        .await
        .expect("first binding succeeds");
    transport
        .bind_runtime(&handle, "sandbox-a")
        .await
        .expect("same binding is idempotent");
    let error = transport
        .bind_runtime(&handle, "sandbox-b")
        .await
        .expect_err("cross-sandbox rebinding is refused");

    assert!(matches!(error, AdapterError::Rejected(_)));
    assert_eq!(
        transport
            .state
            .lock()
            .await
            .bindings
            .get(&handle)
            .map(|binding| binding.sandbox_id.as_str()),
        Some("sandbox-a")
    );
}

#[tokio::test]
async fn hosted_capacity_recovery_maps_an_unadvertised_runtime_endpoint_to_unsupported() {
    let response = http_response("404 Not Found", &[("Content-Length", "0".into())], &[]);
    let (transport, provider, runtime) = transport_fixture(response).await;
    let request = crate::agent_capacity_recovery::tests::request(None);
    let (updates, _received) = tokio::sync::mpsc::channel(1);

    assert!(matches!(
        transport
            .reattach_existing_capacity_recovery(&request, updates)
            .await,
        Err(crate::agent_capacity_recovery::CapacityRecoveryError::Unsupported)
    ));
    provider.await.expect("provider fixture completes");
    runtime.await.expect("runtime fixture completes");
}

#[tokio::test]
async fn cold_provider_transport_exchanges_prepared_agent_status_without_receipts_or_owner() {
    let request = crate::PreparedAgentStatusRequest {
        sandbox_id: "sbx-prepared-1".into(),
        generation: 1,
        home_identity: "A".repeat(43),
        boot_id: "a".repeat(32),
        workspace_id: "ws-prepared-1".into(),
        slot: AgentSlot::new("agt-prepared-1"),
        open_rt_op_id: "b".repeat(64),
        conversation_id: crate::ConversationId::new("conv-prepared-1"),
        authority_fence: 7,
    };
    let status = crate::PreparedAgentStatus {
        sandbox_id: request.sandbox_id.clone(),
        generation: request.generation,
        home_identity: request.home_identity.clone(),
        boot_id: request.boot_id.clone(),
        workspace_id: request.workspace_id.clone(),
        slot: request.slot.clone(),
        open_rt_op_id: request.open_rt_op_id.clone(),
        conversation_id: request.conversation_id.clone(),
        authority_fence: request.authority_fence,
    };
    let (transport, provider, runtime) = transport_fixture(json_response(
        &ResponseFrame::PreparedAgentStatus(status.clone()),
    ))
    .await;
    assert!(transport.state.lock().await.attachment_receipts.is_empty());

    let reply = transport
        .exchange(
            &RuntimeHandle::new("sbx-handle-1"),
            RequestFrame::PreparedAgentStatus(request.clone()),
        )
        .await
        .expect("cold transport prepared agent status succeeds");
    assert_eq!(reply, ResponseFrame::PreparedAgentStatus(status.clone()));
    provider.await.expect("provider fixture completes");
    let raw = String::from_utf8(runtime.await.expect("runtime fixture completes")).unwrap();
    assert!(raw.starts_with("POST /proxy/3001/runtime/control HTTP/1.1\r\n"));
    let lower = raw.to_ascii_lowercase();
    assert!(!lower.contains(crate::owner_protocol::OWNER_HEADER));
    assert!(!lower.contains(crate::owner_protocol::SANDBOX_OWNER_HEADER));
    assert!(raw.contains("\"t\":\"prepared_agent_status\""));

    let mut wrong = status;
    wrong.conversation_id = crate::ConversationId::new("conv-different");
    let (transport, provider, runtime) =
        transport_fixture(json_response(&ResponseFrame::PreparedAgentStatus(wrong))).await;
    let error = transport
        .exchange(
            &RuntimeHandle::new("sbx-handle-1"),
            RequestFrame::PreparedAgentStatus(request),
        )
        .await
        .expect_err("uncorrelated prepared agent status must be rejected");
    assert!(matches!(error, AdapterError::Rejected(_)));
    provider.await.expect("provider fixture completes");
    runtime.await.expect("runtime fixture completes");
}

async fn receive_websocket_json(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
) -> serde_json::Value {
    let frame = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .expect("ACP request arrives")
        .expect("ACP socket remains open")
        .expect("ACP request is readable");
    let Message::Binary(frame) = frame else {
        panic!("expected binary ACP request, received {frame:?}");
    };
    assert_eq!(frame.first(), Some(&super::super::acp::LANE_CONVERSATION));
    serde_json::from_slice(&frame[1..]).expect("ACP request is JSON")
}

#[path = "provider_permission_open_tests.rs"]
mod permission_open_tests;
#[path = "provider_raw_output_open_tests.rs"]
mod raw_output_open_tests;

#[path = "provider_open_tests.rs"]
mod open_tests;

#[path = "provider_status_compatibility_tests.rs"]
mod status_compatibility;

#[path = "provider_output_json_tests.rs"]
mod output_json_policy;

#[path = "provider_capacity_recovery_tests.rs"]
mod capacity_recovery;
