use super::*;
use crate::hosted::{HostedControlTransport, HostedMutation, HostedMutationReceipt};

#[tokio::test]
async fn v4_native_and_exec_routes_keep_identity_and_typed_conflict() {
    use super::super::super::open::{attachment_settings, open_fixture, serve_retained_open};
    for mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        tokio::time::timeout(Duration::from_secs(15), async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let fixture = Fixture::start(Mode::Forward(listener.local_addr().unwrap()), mode).await;
            let token = fixture.endpoint().await.control_token().unwrap().to_owned();
            let (request, receipt) = open_fixture();
            let expected = request.clone();
            let retained = receipt.receipt.clone();
            let server = tokio::spawn(async move {
                let retained =
                    runtime_fixture::serve_open_replay(&listener, &token, expected, retained).await;
                serve_retained_open(&listener, &token, &retained).await;
            });
            let handle = handle();
            let transport = fixture.transport.as_ref();
            transport
                .bind_runtime(&handle, "logical-sandbox")
                .await
                .unwrap();
            let original = HostedMutation::OpenComplete(request.clone());
            let replay = HostedMutation::OpenComplete(FencedRequest {
                authority_fence: 8,
                ..request
            });
            assert!(matches!(
                transport.exchange_mutation(&handle, &original).await,
                Err(AdapterError::Unavailable(_))
            ));
            assert_eq!(
                transport.exchange_mutation(&handle, &original).await,
                Err(AdapterError::StaleFence { current_fence: 8 })
            );
            for _ in 0..2 {
                assert!(matches!(
                    transport.exchange_mutation(&handle, &replay).await,
                    Err(AdapterError::Rejected(_))
                ));
            }
            assert_eq!(
                transport.exchange_mutation(&handle, &replay).await.unwrap(),
                HostedMutationReceipt::OpenComplete(FencedReceipt::new(8, receipt.receipt.clone()))
            );
            let (updates, mut received) = tokio::sync::mpsc::channel(8);
            let attached = transport
                .attach_agent(
                    &handle,
                    &receipt.receipt.resources.agent_id,
                    8,
                    receipt.receipt.conversation_id.0.as_ref(),
                    &receipt.receipt.resources.worktree_path,
                    attachment_settings(),
                    updates,
                )
                .await
                .unwrap();
            assert_eq!(attached.conversation_id.as_deref(), Some("conversation-1"));
            for cursor in 1..=3 {
                let crate::ConversationUpdate::RuntimeOutput { receipt, update } =
                    received.recv().await.unwrap()
                else {
                    panic!("expected retained output");
                };
                assert_eq!(receipt.source.cursor, cursor);
                assert_eq!(update.is_some(), cursor == 3);
                receipt.acknowledge().await.unwrap();
            }
            server.await.unwrap();
            transport.retire(&handle).await.unwrap();
            fixture.drained().await;
        })
        .await
        .unwrap_or_else(|_| panic!("{mode:?} open replay timed out"));
    }
}

#[tokio::test]
async fn stop_replay_keeps_a_successor_attachment_usable() {
    use super::super::super::open::{attachment_settings, open_fixture, serve_retained_open};
    use crate::wire::v4::{ControlRequest, ControlResponse, StopAgentPayload, StopAgentReceipt};

    for mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        tokio::time::timeout(Duration::from_secs(15), async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let fixture = Fixture::start(Mode::Forward(listener.local_addr().unwrap()), mode).await;
            let token = fixture.endpoint().await.control_token().unwrap().to_owned();
            let (mut open, opened) = open_fixture();
            let provenance = open.provenance.clone().unwrap();
            let stop = FencedRequest::new_v4(
                7,
                StopAgentPayload {
                    rt_op_id: "d".repeat(64),
                    slot: opened.receipt.resources.agent_id.clone(),
                },
                provenance,
            );
            open.authority_fence = 8;
            open.provenance.as_mut().unwrap().originating_fence = 8;
            let server_stop = stop.clone();
            let server_open = open.clone();
            let successor = opened.receipt.clone();
            let (replayed, after_replay) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = runtime_fixture::read_request(&mut stream).await.unwrap();
                assert!(request.starts_with("POST /runtime/control "));
                let (_, body) = request.split_once("\r\n\r\n").unwrap();
                assert_eq!(
                    serde_json::from_str::<ControlRequest>(body).unwrap(),
                    ControlRequest::StopAgent(server_stop.clone())
                );
                let recorded = StopAgentReceipt {
                    rt_op_id: server_stop.request.rt_op_id.clone(),
                    slot: server_stop.request.slot.clone(),
                    live_processes: 0,
                };
                stream.shutdown().await.unwrap();
                drop(stream);

                let (mut stream, _) = listener.accept().await.unwrap();
                let request = runtime_fixture::read_request(&mut stream).await.unwrap();
                assert!(request.starts_with("POST /runtime/agents/open-complete "));
                let (_, body) = request.split_once("\r\n\r\n").unwrap();
                assert_eq!(
                    serde_json::from_str::<crate::wire::v4::OpenAgentCompleteRequest>(body)
                        .unwrap(),
                    server_open
                );
                let receipt = FencedReceipt::new(8, successor.clone());
                write_json_reply(&mut stream, &receipt).await;
                drop(stream);

                let mut socket = serve_retained_open(&listener, &token, &successor).await;
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = runtime_fixture::read_request(&mut stream).await.unwrap();
                assert!(request.starts_with("POST /runtime/control "));
                let (_, body) = request.split_once("\r\n\r\n").unwrap();
                assert_eq!(
                    serde_json::from_str::<ControlRequest>(body).unwrap(),
                    ControlRequest::StopAgent(FencedRequest {
                        authority_fence: 9,
                        ..server_stop
                    })
                );
                let receipt = ControlResponse::StopAgent(FencedReceipt::new(9, recorded));
                write_json_reply(&mut stream, &receipt).await;
                after_replay.await.unwrap();
                let mut output = vec![0x04];
                output.extend_from_slice(uuid::Uuid::from_u128(1).as_bytes());
                output.extend_from_slice(&4u64.to_be_bytes());
                output.extend(
                    serde_json::to_vec(&json!({
                        "jsonrpc": "2.0", "method": "session/update", "params": {
                            "sessionId": successor.conversation_id,
                            "update": {
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": "after replay" },
                            },
                        },
                    }))
                    .unwrap(),
                );
                socket.send(Message::Binary(output)).await.unwrap();
                let Message::Binary(ack) = socket.next().await.unwrap().unwrap() else {
                    panic!("successor did not acknowledge output");
                };
                assert_eq!(ack[0], 0x05);
                assert_eq!(&ack[17..], &4u64.to_be_bytes());
            });

            let handle = handle();
            let transport = fixture.transport.as_ref();
            transport
                .bind_runtime(&handle, "logical-sandbox")
                .await
                .unwrap();
            assert!(matches!(
                transport
                    .exchange_mutation(&handle, &HostedMutation::Stop(stop.clone()))
                    .await,
                Err(AdapterError::Unavailable(_))
            ));
            let receipt = transport
                .exchange_mutation(&handle, &HostedMutation::OpenComplete(open))
                .await
                .unwrap();
            assert_eq!(
                receipt,
                HostedMutationReceipt::OpenComplete(FencedReceipt::new(8, opened.receipt.clone()))
            );
            let (updates, mut received) = tokio::sync::mpsc::channel(8);
            let successor = transport
                .attach_agent(
                    &handle,
                    &opened.receipt.resources.agent_id,
                    8,
                    opened.receipt.conversation_id.0.as_ref(),
                    &opened.receipt.resources.worktree_path,
                    attachment_settings(),
                    updates,
                )
                .await
                .unwrap();
            assert_eq!(successor.conversation_id.as_deref(), Some("conversation-1"));
            for cursor in 1..=3 {
                acknowledge_output(&mut received, cursor).await;
            }
            let mut replay = stop;
            replay.authority_fence = 9;
            assert_eq!(
                transport
                    .exchange_mutation(&handle, &HostedMutation::Stop(replay.clone()))
                    .await
                    .unwrap(),
                HostedMutationReceipt::Stop(FencedReceipt::new(
                    9,
                    StopAgentReceipt {
                        rt_op_id: replay.request.rt_op_id,
                        slot: replay.request.slot,
                        live_processes: 0,
                    },
                ))
            );
            replayed.send(()).unwrap();
            acknowledge_output(&mut received, 4).await;
            server.await.unwrap();
            transport.retire(&handle).await.unwrap();
            fixture.drained().await;
        })
        .await
        .unwrap_or_else(|_| panic!("{mode:?} Stop replay timed out"));
    }
}

async fn write_json_reply(stream: &mut tokio::net::TcpStream, body: &impl serde::Serialize) {
    let bytes = serde_json::to_vec(body).unwrap();
    let headers = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(headers.as_bytes()).await.unwrap();
    stream.write_all(&bytes).await.unwrap();
    stream.shutdown().await.unwrap();
}

async fn acknowledge_output(
    received: &mut tokio::sync::mpsc::Receiver<crate::ConversationUpdate>,
    cursor: u64,
) {
    let crate::ConversationUpdate::RuntimeOutput { receipt, .. } = received.recv().await.unwrap()
    else {
        panic!("expected retained runtime output");
    };
    assert_eq!(receipt.source.cursor, cursor);
    receipt.acknowledge().await.unwrap();
}

#[tokio::test]
async fn native_api_stream_carries_authenticated_control_history_and_websocket() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::Success, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        assert_eq!(
            fixture
                .transport
                .control(&endpoint, &RequestFrame::Resources)
                .await
                .unwrap(),
            ResponseFrame::Resources(ResourceReading::default())
        );
        assert_eq!(
            fixture
                .transport
                .export_agent_history(&handle(), &AgentSlot::new("agent-a"))
                .await
                .unwrap(),
            b"{\"history\":[]}"
        );
        let mut socket = fixture
            .transport
            .connect(&endpoint, &AgentSlot::new("agent-a"))
            .await
            .unwrap();
        socket
            .send(Message::Binary(vec![0x02, 1, 2, 3]))
            .await
            .unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::Binary(vec![0x02, 1, 2, 3])
        );
        drop(socket);
        fixture.drained().await;
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 3);
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 3);
    }
}

#[tokio::test]
async fn native_api_stream_rejects_replaced_pod_before_open_and_wrong_ownership() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        for ownership in [false, true] {
            let fixture = Fixture::start(Mode::Success, transport_mode).await;
            let endpoint = fixture.endpoint().await;
            if ownership {
                fixture.state.wrong_owner.store(true, Ordering::SeqCst);
            } else {
                fixture.state.replaced.store(true, Ordering::SeqCst);
            }
            assert!(fixture
                .transport
                .control(&endpoint, &RequestFrame::Resources)
                .await
                .is_err());
            assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 0);
            assert!(fixture.state.requests.lock().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn native_api_stream_rejects_replacement_during_open_before_sending_token() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::ReplaceOnOpen, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        assert!(fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await
            .unwrap_err()
            .to_string()
            .contains("Pod changed"));
        fixture.drained().await;
        assert!(fixture.state.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_api_stream_scrubs_refusals_channel_errors_and_runtime_error_bodies() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        for mode in [
            Mode::Forbidden,
            Mode::Throttled,
            Mode::ErrorChannel,
            Mode::HttpError,
        ] {
            let fixture = Fixture::start(mode, transport_mode).await;
            let endpoint = fixture.endpoint().await;
            let error = fixture
                .transport
                .control(&endpoint, &RequestFrame::Resources)
                .await
                .unwrap_err();
            let text = format!("{error:?}");
            assert!(!text.contains(ERROR_SECRET));
            assert!(!text.contains(API_TOKEN));
            assert!(!text.contains(endpoint.control_token().unwrap()));
            if matches!(mode, Mode::Forbidden) {
                assert!(matches!(error, AdapterError::Rejected(_)));
            }
            if matches!(mode, Mode::Throttled) {
                assert!(matches!(error, AdapterError::AtCapacity(_)));
            }
            fixture.drained().await;
            assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn native_api_stream_never_retries_a_control_request_after_lost_response() {
    use crate::hosted::memory::lifecycle_tests::{bootstrap_request, fixture as memory_fixture};
    use crate::wire::v4::{BootstrapRuntimeRequest, BOOTSTRAP_RUNTIME_PATH};

    let (_, _, _, identity) = memory_fixture().await;
    let request = bootstrap_request(&identity, "native-bootstrap-once");
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::LostResponse, transport_mode).await;
        fixture
            .transport
            .bind_runtime(&handle(), &identity.sandbox_id)
            .await
            .unwrap();
        let mutation = HostedMutation::Bootstrap(request.clone());
        assert!(matches!(
            fixture
                .transport
                .exchange_mutation(&handle(), &mutation)
                .await,
            Err(AdapterError::Unavailable(_))
        ));
        fixture.drained().await;
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
        let requests = fixture.state.requests.lock().unwrap();
        let [sent] = requests.as_slice() else {
            panic!("sent {} requests after one mutation", requests.len());
        };
        let (headers, body) = sent.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            headers.lines().next().unwrap(),
            format!("POST {BOOTSTRAP_RUNTIME_PATH} HTTP/1.1")
        );
        assert_eq!(
            serde_json::from_str::<BootstrapRuntimeRequest>(body).unwrap(),
            request
        );
    }
}

#[tokio::test]
async fn native_api_stream_cancellation_and_oversized_chunked_body_close_forwarder() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        for mode in [Mode::Stall, Mode::StallAfterOpen, Mode::LargeBody] {
            let fixture = Fixture::start(mode, transport_mode).await;
            let endpoint = fixture.endpoint().await;
            let operation = fixture.transport.native_http(
                &endpoint,
                http::Method::POST,
                endpoint.control().unwrap(),
                b"{}".to_vec(),
                32,
            );
            let result = tokio::time::timeout(Duration::from_millis(250), operation).await;
            if matches!(mode, Mode::Stall | Mode::StallAfterOpen) {
                assert!(result.is_err());
            } else {
                assert!(matches!(result.unwrap(), Err(AdapterError::Rejected(_))));
            }
            fixture.drained().await;
            assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn native_api_stream_scrubs_runtime_token_from_typed_failure() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::WireError, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        let response = fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await
            .unwrap();
        let ResponseFrame::Failure(failure) = response else {
            panic!("expected typed failure");
        };
        assert_eq!(failure.detail, "echoed credential [redacted]");
        fixture.drained().await;
    }
}

#[tokio::test]
async fn native_api_stream_silent_upstream_close_refuses_further_writes() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::SilentClose, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        let stream = fixture
            .transport
            .native_stream(&endpoint, RuntimeStreamKind::Conversation)
            .await;
        let Ok(mut stream) = stream else {
            assert_eq!(transport_mode, NativeRuntimeTransport::KubernetesExec);
            fixture.drained().await;
            continue;
        };
        let mut bytes = [0; 1];
        let closed = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut bytes))
            .await
            .unwrap();
        assert!(closed.is_err() || closed.unwrap() == 0);
        assert!(stream
            .write_all(b"must-not-reach-a-closed-runtime")
            .await
            .is_err());
        drop(stream);
        fixture.drained().await;
        assert!(fixture.state.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_api_stream_conversations_have_a_shared_bound_and_reserve_control_capacity() {
    for transport_mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::Success, transport_mode).await;
        let endpoint = fixture.endpoint().await;
        let mut streams = Vec::new();
        for _ in 0..64 {
            streams.push(
                fixture
                    .transport
                    .native_stream(&endpoint, RuntimeStreamKind::Conversation)
                    .await
                    .unwrap(),
            );
        }
        assert!(matches!(
            fixture
                .transport
                .native_stream(&endpoint, RuntimeStreamKind::Conversation)
                .await,
            Err(AdapterError::RuntimeCapacity(_))
        ));
        fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await
            .unwrap();
        drop(streams.pop());
        streams.push(
            fixture
                .transport
                .native_stream(&endpoint, RuntimeStreamKind::Conversation)
                .await
                .unwrap(),
        );
        drop(streams);
        fixture.drained().await;
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 66);
    }
}

#[tokio::test]
async fn native_exec_success_status_preserves_buffered_stdout_and_refuses_writes() {
    let fixture = Fixture::start(Mode::BufferedExit, NativeRuntimeTransport::KubernetesExec).await;
    let endpoint = fixture.endpoint().await;
    let mut stream = fixture
        .transport
        .native_stream(&endpoint, RuntimeStreamKind::Request)
        .await
        .unwrap();
    fixture.drained().await;
    // Let the kube driver observe the exit while the caller deliberately delays reading.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(stream.write_all(b"after-exit").await.is_err());
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    assert_eq!(bytes, b"buffered-response");
    assert!(fixture.state.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn native_exec_history_drains_large_buffered_response_after_successful_exit() {
    let fixture = Fixture::start(
        Mode::BufferedHistoryExit,
        NativeRuntimeTransport::KubernetesExec,
    )
    .await;
    let expected = "{\"history\":\"".to_owned() + &"x".repeat(48 * 1024) + "\"}\n";
    for _ in 0..8 {
        let history = fixture
            .transport
            .export_agent_history(&handle(), &AgentSlot::new("agent-a"))
            .await
            .unwrap();
        assert_eq!(history, expected.as_bytes());
    }
    fixture.drained().await;
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 8);
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 8);
}

#[tokio::test]
async fn native_exec_readiness_failure_and_cancellation_never_send_runtime_credentials() {
    for mode in [Mode::StallBeforeReady, Mode::InvalidReady] {
        let fixture = Fixture::start(mode, NativeRuntimeTransport::KubernetesExec).await;
        let endpoint = fixture.endpoint().await;
        let result = tokio::time::timeout(
            Duration::from_millis(100),
            fixture
                .transport
                .control(&endpoint, &RequestFrame::Resources),
        )
        .await;
        if matches!(mode, Mode::StallBeforeReady) {
            assert!(result.is_err());
        } else {
            assert!(matches!(result.unwrap(), Err(AdapterError::Rejected(_))));
        }
        fixture.drained().await;
        assert!(fixture.state.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn capacity_recovery_proof_uses_the_selected_authenticated_native_transport() {
    use crate::hosted::HostedControlTransport as _;
    for mode in [
        NativeRuntimeTransport::KubernetesPortforward,
        NativeRuntimeTransport::KubernetesExec,
    ] {
        let fixture = Fixture::start(Mode::Success, mode).await;
        let endpoint = fixture.endpoint().await;
        let mut request = crate::agent_capacity_recovery::tests::request(None);
        request.target.runtime = handle();
        let proof = fixture
            .transport
            .capacity_recovery_proof(&endpoint, &request)
            .await
            .unwrap();
        proof.confirmation.validate_for(&request).unwrap();
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 1);
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[path = "provider_transport_checkpoint_tests.rs"]
mod checkpoint;
