use super::*;
use crate::wire::v4::{
    OpenAgentCompleteRequest, OpenAgentCompleteResponse, OPEN_AGENT_COMPLETE_PATH,
};
use tokio::io::AsyncRead;

fn is_open_complete(request: &str) -> bool {
    request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        == Some(OPEN_AGENT_COMPLETE_PATH)
}

fn open_complete_receipt(request: &str) -> OpenAgentCompleteResponse {
    use crate::wire::v4::{OpenAgentCompleteReceipt, PreparedAgentResources};
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    let request: OpenAgentCompleteRequest = serde_json::from_str(body).unwrap();
    let plan = request.request.resources;
    let slot = plan.agent_id.as_str();
    let branch = format!("cma/{}-{}", plan.worktree.name, request.request.rt_op_id);
    FencedReceipt::new(
        request.authority_fence,
        OpenAgentCompleteReceipt {
            rt_op_id: request.request.rt_op_id,
            conversation_id: crate::ConversationId::new(format!("conversation-{slot}")),
            resources: PreparedAgentResources {
                worktree_path: format!(
                    "/home/{}/.worktrees/{}",
                    plan.worktree.workspace, plan.worktree.name
                ),
                branch,
                base_commit: if super::super::super::super::reply::valid_git_commit(&plan.base) {
                    plan.base
                } else {
                    "b".repeat(40)
                },
                home: format!("/home/.cma/agents/{slot}/home"),
                agent_id: plan.agent_id,
            },
        },
    )
}

pub(super) async fn serve_runtime(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    mode: Mode,
    state: Arc<State>,
    token: String,
) {
    loop {
        let Some(request) = read_request(&mut stream).await else {
            return;
        };
        assert!(request
            .to_ascii_lowercase()
            .contains(&format!("x-cma-runtime-token: {token}")));
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        assert!(!request.contains(API_TOKEN));
        state.requests.lock().unwrap().push(request.clone());
        let ownership_request = request
            .lines()
            .next()
            .unwrap()
            .contains("/manager-ownership/");
        while if ownership_request {
            state.hold_ownership_response.load(Ordering::SeqCst)
        } else {
            state.hold_response.load(Ordering::SeqCst)
                || (is_open_complete(&request) && state.hold_open_response.load(Ordering::SeqCst))
        } {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if request.starts_with("POST /runtime/manager-ownership/challenge ")
            || request.starts_with("POST /runtime/manager-ownership/confirm ")
        {
            let delay = state.sandbox_owner_delay_ms.load(Ordering::SeqCst);
            if delay != 0 {
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
            }
        }
        let fault = if ownership_request && matches!(state.fault.load(Ordering::SeqCst), 1 | 7) {
            0
        } else {
            state.fault.swap(0, Ordering::SeqCst)
        };
        match fault {
            1 => return,
            2 => {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{}")
                    .await;
                return;
            }
            3 => {
                let _ = stream
                    .write_all(b"HTTP/1.1 500 Error\r\nContent-Length: 100\r\n\r\nprivate")
                    .await;
                return;
            }
            4 => {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nbad")
                    .await;
                return;
            }
            5 => {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n")
                    .await;
                std::future::pending::<()>().await;
            }
            6 => {
                let body =
                    serde_json::to_string(&ResponseFrame::Failure(crate::wire::WireFailure {
                        operation: crate::wire::WireOperation::RuntimeStatus,
                        code: "mismatched".into(),
                        detail: "wrong operation".into(),
                        retryable: false,
                    }))
                    .unwrap();
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                continue;
            }
            7 => {
                assert!(is_open_complete(&request), "fault 7 requires OpenComplete");
                let mut receipt = open_complete_receipt(&request);
                receipt.authority_fence += 1;
                let body = serde_json::to_string(&receipt).unwrap();
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                continue;
            }
            8 => {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nx-cma-desktop-state: failed\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
                return;
            }
            9 => {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
                return;
            }
            10 => {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nx-cma-desktop-state: failed\r\nx-cma-desktop-state: failed\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
                return;
            }
            11 => {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nx-cma-desktop-state: failed\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
                return;
            }
            12 => {
                assert!(request.starts_with("POST /runtime/desktop/ownership/challenge "));
                let _ = stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nx-cma-desktop-state: starting\r\nRetry-After: 1\r\nContent-Length: 0\r\n\r\n")
                    .await;
                return;
            }
            fault
                if fault >= 1000
                    && ownership_failures::respond(&mut stream, &request, &state, fault).await =>
            {
                return;
            }
            _ => {}
        }
        if request.starts_with("GET /readyz ") {
            let body = *state.desktop_readiness.lock().unwrap();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(response.as_bytes()).await.is_err() {
                return;
            }
            continue;
        }
        match mode {
            Mode::LostResponse => return,
            Mode::Stall => {
                std::future::pending::<()>().await;
                return;
            }
            Mode::HttpError => {
                let body = format!("{ERROR_SECRET} {token}");
                let _ = stream
                    .write_all(
                        format!(
                        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                        .as_bytes(),
                    )
                    .await;
                return;
            }
            Mode::LargeBody => {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n40\r\n")
                    .await;
                let _ = stream.write_all(&[b'x'; 64]).await;
                let _ = stream.write_all(b"\r\n").await;
                std::future::pending::<()>().await;
            }
            _ => {}
        }
        if request.to_ascii_lowercase().contains("upgrade: websocket") {
            if request.starts_with("GET /runtime/desktop ") {
                assert!(request
                    .to_ascii_lowercase()
                    .contains("x-cma-desktop-owner:"));
            } else {
                assert!(
                    request.starts_with("GET /runtime/agents/agent-a/conversation?outputAck=1 ")
                );
            }
            let key = request
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key"))
                        .map(|(_, v)| v.trim())
                })
                .unwrap();
            let accept =
                tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
            stream.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes()).await.unwrap();
            let mut socket = tokio_tungstenite::WebSocketStream::from_raw_socket(
                stream,
                tokio_tungstenite::tungstenite::protocol::Role::Server,
                None,
            )
            .await;
            while let Some(Ok(message)) = socket.next().await {
                if socket.send(message).await.is_err() {
                    return;
                }
            }
        } else {
            let mut content_type = "application/json";
            let body = if is_open_complete(&request) {
                serde_json::to_string(&open_complete_receipt(&request)).unwrap()
            } else if request.starts_with("POST /runtime/restore-reopen-batch ") {
                use crate::wire::v4::{RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest};
                let (_, body) = request.split_once("\r\n\r\n").unwrap();
                let reopen: RestoreAndReopenBatchRequest = serde_json::from_str(body).unwrap();
                let owner = request
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case(crate::owner_protocol::SANDBOX_OWNER_HEADER)
                            .then_some(value.trim())
                    })
                    .expect("Reopen carries the acknowledged Sandbox owner");
                let owner =
                    crate::owner_protocol::SandboxTransportOwner::from_header(owner).unwrap();
                assert_eq!(owner.runtime, reopen.provenance.as_ref().unwrap().runtime);
                assert_eq!(
                    state
                        .sandbox_acknowledgements
                        .lock()
                        .unwrap()
                        .get(&owner.runtime.sandbox_id),
                    Some(&owner)
                );
                serde_json::to_string(&FencedReceipt::new(
                    reopen.authority_fence,
                    RestoreAndReopenBatchReceipt {
                        rt_op_id: reopen.request.rt_op_id,
                        agents: Vec::new(),
                    },
                ))
                .unwrap()
            } else if request.starts_with("POST /runtime/agents/agent-1/purge ") {
                use crate::wire::v4::{PurgeAgentSlotReceipt, PurgeAgentSlotRequest};
                let (_, body) = request.split_once("\r\n\r\n").unwrap();
                let purge: PurgeAgentSlotRequest = serde_json::from_str(body).unwrap();
                serde_json::to_string(&FencedReceipt::new(
                    purge.authority_fence,
                    PurgeAgentSlotReceipt {
                        rt_op_id: purge.request.rt_op_id,
                        slot: purge.request.slot,
                    },
                ))
                .unwrap()
            } else if request.starts_with("POST /runtime/control ") {
                if matches!(mode, Mode::WireError) {
                    serde_json::to_string(&ResponseFrame::Failure(crate::wire::WireFailure {
                        operation: crate::wire::WireOperation::Resources,
                        code: "runtime_failure".into(),
                        detail: format!("echoed credential {token}"),
                        retryable: false,
                    }))
                    .unwrap()
                } else if matches!(mode, Mode::Persistent) {
                    let response = persistent_response(&request);
                    let policy = *state.startup_policy.lock().unwrap();
                    let policy_accept = format!(
                        "accept: {}",
                        crate::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE
                    );
                    if let Some(enabled) = policy.filter(|_| {
                        request
                            .lines()
                            .any(|line| line.eq_ignore_ascii_case(&policy_accept))
                    }) {
                        let ResponseFrame::RuntimeStatus(runtime) =
                            serde_json::from_str(&response).unwrap()
                        else {
                            panic!("expected runtime status")
                        };
                        content_type = crate::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE;
                        serde_json::to_string(&crate::RuntimeStartupPolicyObservation {
                            runtime,
                            legacy_journal_recovery_enabled: enabled,
                        })
                        .unwrap()
                    } else {
                        response
                    }
                } else {
                    serde_json::to_string(&ResponseFrame::Resources(ResourceReading::default()))
                        .unwrap()
                }
            } else if request.starts_with("POST /runtime/agents/agent/capacity-recovery ") {
                let request =
                    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                let fault = state.capacity_proof_fault.lock().unwrap().take();
                if matches!(fault, Some(CapacityProofFault::Malformed)) {
                    "not JSON".into()
                } else {
                    let mut confirmation =
                        crate::agent_capacity_recovery::tests::confirmation(&request);
                    if matches!(fault, Some(CapacityProofFault::DifferentChallenge)) {
                        confirmation.request.challenge = "e".repeat(32);
                    }
                    serde_json::to_string(
                        &crate::agent_capacity_recovery::CapacityRecoveryNativeProof {
                            confirmation,
                            cwd: "/workspace".into(),
                        },
                    )
                    .unwrap()
                }
            } else if ownership_request {
                use crate::owner_protocol::*;
                let body = request.split_once("\r\n\r\n").unwrap().1;
                if request.starts_with("POST /runtime/manager-ownership/challenge ") {
                    let startup = request
                        .split_once("\r\n\r\n")
                        .unwrap()
                        .0
                        .to_ascii_lowercase()
                        .contains("x-cma-sandbox-startup-receiver: 1");
                    serde_json::to_string(&SandboxOwnerChallenge {
                        owner: serde_json::from_str(body).unwrap(),
                        nonce: uuid::Uuid::new_v4().to_string(),
                        valid_for_ms: if startup { 3_000 } else { SANDBOX_RECEIVER_LEASE_MS },
                    })
                    .unwrap()
                } else if request.starts_with("POST /runtime/manager-ownership/confirm ") {
                    let confirmation: SandboxOwnerConfirmation =
                        serde_json::from_str(body).unwrap();
                    state.sandbox_acknowledgements.lock().unwrap().insert(
                        confirmation.owner.runtime.sandbox_id.clone(),
                        confirmation.owner.clone(),
                    );
                    serde_json::to_string(&SandboxOwnerAcknowledgement {
                        owner: confirmation.owner,
                    })
                    .unwrap()
                } else if request.lines().next().unwrap().contains("/challenge ") {
                    let _: TransportOwner = serde_json::from_str(body).unwrap();
                    serde_json::to_string(&OwnerChallenge {
                        protocol: OWNER_PROTOCOL_VERSION,
                        nonce: uuid::Uuid::new_v4().to_string(),
                        valid_for_ms: RECEIVER_LEASE_MS,
                    })
                    .unwrap()
                } else {
                    let owner = if request.lines().next().unwrap().contains("/confirm ") {
                        state.ownership_confirmations.fetch_add(1, Ordering::SeqCst);
                        serde_json::from_str::<OwnerConfirmation>(body)
                            .unwrap()
                            .owner
                    } else {
                        assert!(request.lines().next().unwrap().contains("/revoke "));
                        serde_json::from_str(body).unwrap()
                    };
                    serde_json::to_string(&OwnerAcknowledgement {
                        protocol: OWNER_PROTOCOL_VERSION,
                        owner,
                    })
                    .unwrap()
                }
            } else if request.starts_with("POST /runtime/desktop/ownership/") {
                use crate::desktop_ownership::wire::*;
                let body = request.split_once("\r\n\r\n").unwrap().1;
                if request.starts_with("POST /runtime/desktop/ownership/challenge ") {
                    let _: DesktopChallengeRequest = serde_json::from_str(body).unwrap();
                    serde_json::to_string(&crate::DesktopOwnershipChallenge {
                        nonce: uuid::Uuid::new_v4().to_string(),
                        valid_for_ms: 10000,
                    })
                    .unwrap()
                } else {
                    let ownership =
                        if request.starts_with("POST /runtime/desktop/ownership/confirm ") {
                            serde_json::from_str::<DesktopConfirmation>(body)
                                .unwrap()
                                .ownership
                        } else {
                            assert!(request.starts_with("POST /runtime/desktop/ownership/revoke "));
                            serde_json::from_str(body).unwrap()
                        };
                    serde_json::to_string(&DesktopAcknowledgement { ownership }).unwrap()
                }
            } else {
                assert!(request.starts_with("GET /runtime/agents/agent-a/history "));
                "{\"history\":[]}".into()
            };
            let keep_alive = matches!(mode, Mode::Persistent)
                && !request
                    .to_ascii_lowercase()
                    .contains("\r\nconnection: close\r\n");
            let connection = if keep_alive { "keep-alive" } else { "close" };
            if stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: {connection}\r\n\r\n{body}", body.len()).as_bytes()).await.is_err() { return; }
            if keep_alive {
                continue;
            }
        }
        return;
    }
}

pub(super) async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Option<String> {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let count = stream.read(&mut buffer).await.ok()?;
        if count == 0 {
            return None;
        }
        request.extend_from_slice(&buffer[..count]);
        assert!(request.len() < 64 * 1024);
        if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..end]);
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .map(str::to_owned)
                })
                .map(|s| s.parse::<usize>().unwrap())
                .unwrap_or(0);
            if request.len() >= end + 4 + length {
                return String::from_utf8(request).ok();
            }
        }
    }
}

fn persistent_response(request: &str) -> String {
    use crate::wire::v4::{ControlRequest, ControlResponse, StopAgentReceipt};
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    if let Ok(ControlRequest::StopAgent(request)) = serde_json::from_str(body) {
        return serde_json::to_string(&ControlResponse::StopAgent(FencedReceipt::new(
            request.authority_fence,
            StopAgentReceipt {
                rt_op_id: request.request.rt_op_id,
                slot: request.request.slot,
                live_processes: 0,
            },
        )))
        .unwrap();
    }
    let response = match serde_json::from_str::<RequestFrame>(body).unwrap() {
        RequestFrame::RuntimeStatus(request) => ResponseFrame::RuntimeStatus(serde_json::from_value(json!({
            "sandbox_id":request.sandbox_id,"generation":request.generation,"home_identity":request.home_identity,
            "boot_id":"a".repeat(32),"installation_ready":true,"credential_ready":false,"restore_pending":false,"agent_processes":0
        })).unwrap()),
        RequestFrame::ReadAgentFile(request) => {
            use sha2::{Digest as _, Sha256};
            assert!(request.home_identity.is_some());
            ResponseFrame::ReadAgentFile(crate::AgentFileReadReceipt {
                path: request.path,
                size_bytes: 3,
                sha256: format!("{:x}", Sha256::digest(b"CMA")),
                content_base64: "Q01B".into(),
            })
        }
        RequestFrame::Resources => ResponseFrame::Resources(ResourceReading::default()),
        _ => panic!("unexpected persistent fixture operation"),
    };
    serde_json::to_string(&response).unwrap()
}

pub(super) async fn serve_response(listener: &tokio::net::TcpListener, reply: &serde_json::Value) {
    serve_response_with_status(listener, "200 OK", reply).await;
}

pub(super) async fn serve_response_with_status(
    listener: &tokio::net::TcpListener,
    status: &str,
    reply: &serde_json::Value,
) {
    let (mut stream, _) = listener.accept().await.unwrap();
    read_request(&mut stream).await.unwrap();
    let body = serde_json::to_vec(reply).unwrap();
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes()).await.unwrap();
    stream.write_all(&body).await.unwrap();
    stream.shutdown().await.unwrap();
}

pub(super) async fn assert_acknowledged_cursor(
    received: &mut tokio::sync::mpsc::Receiver<crate::ConversationUpdate>,
    stream: uuid::Uuid,
    cursor: u64,
) {
    let crate::ConversationUpdate::RuntimeOutput { receipt, .. } = received.recv().await.unwrap()
    else {
        panic!("expected retained output");
    };
    assert_eq!(receipt.source.stream_id, stream.to_string());
    assert_eq!(receipt.source.cursor, cursor);
    receipt.acknowledge().await.unwrap();
}

#[path = "provider_ownership_native_tests.rs"]
mod ownership_failures;
