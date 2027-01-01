use super::*;
use crate::hosted::live::{HostedControlTransport, HostedMutation};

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
            let fallback = transport_mode == NativeRuntimeTransport::KubernetesExec
                && matches!(mode, Mode::ErrorChannel);
            if fallback {
                assert_eq!(
                    fixture.state.runtime_bytes.load(Ordering::SeqCst),
                    0,
                    "runtime stdin received before relay readiness"
                );
            }
            assert_eq!(
                fixture.state.opened.load(Ordering::SeqCst),
                1 + usize::from(fallback)
            );
            assert_eq!(
                fixture.state.requests.lock().unwrap().len(),
                usize::from(matches!(mode, Mode::HttpError)),
                "only a runtime HTTP error follows a delivered request"
            );
        }
    }
}

#[tokio::test]
async fn native_api_stream_never_retries_a_control_request_after_lost_response() {
    use crate::hosted::live::memory::lifecycle_tests::{bootstrap_request, fixture as memory_fixture};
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
            .native_stream(&endpoint, RuntimeStreamKind::CONVERSATION)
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
                    .native_stream(&endpoint, RuntimeStreamKind::CONVERSATION)
                    .await
                    .unwrap(),
            );
        }
        assert!(matches!(
            fixture
                .transport
                .native_stream(&endpoint, RuntimeStreamKind::CONVERSATION)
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
                .native_stream(&endpoint, RuntimeStreamKind::CONVERSATION)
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
        .native_stream(
            &endpoint,
            crate::runtime_stream::REQUEST_STREAM_ADMISSION,
        )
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
    use crate::hosted::live::HostedControlTransport as _;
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

#[tokio::test]
async fn native_capacity_proof_recycles_only_a_confirmed_reply() {
    use crate::agent_capacity_recovery::CapacityRecoveryError;

    for fault in [
        CapacityProofFault::Malformed,
        CapacityProofFault::DifferentChallenge,
    ] {
        let fixture =
            Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesPortforward).await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "sandbox-fixture", &"a".repeat(64))
            .await
            .unwrap();
        let endpoint = fixture.endpoint().await;
        let mut request = crate::agent_capacity_recovery::tests::request(None);
        request.target.runtime = handle();
        *fixture.state.capacity_proof_fault.lock().unwrap() = Some(fault);

        assert_eq!(
            fixture.transport.capacity_recovery_proof(&endpoint, &request).await,
            Err(CapacityRecoveryError::StateUnconfirmed)
        );
        assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);

        for _ in 0..2 {
            let proof = fixture
                .transport
                .capacity_recovery_proof(&endpoint, &request)
                .await
                .unwrap();
            assert_eq!(proof.confirmation.request, request);
            assert_eq!(proof.cwd, "/workspace");
            assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 2);
        }
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 3);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[path = "provider_transport_checkpoint_tests.rs"]
mod checkpoint;

pub(super) async fn serve_open_replay(
    listener: &tokio::net::TcpListener,
    token: &str,
    mut expected: crate::wire::v4::OpenAgentCompleteRequest,
    receipt: crate::wire::v4::OpenAgentCompleteReceipt,
) -> crate::wire::v4::OpenAgentCompleteReceipt {
    use crate::wire::v4::{MutationRefusal, OpenAgentCompleteRequest, OPEN_AGENT_COMPLETE_PATH};
    let mut recorded = BTreeMap::new();
    for (attempt, fence) in [7, 7, 8, 8, 8].into_iter().enumerate() {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = runtime_fixture::read_request(&mut stream).await.unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            headers.lines().next().unwrap(),
            format!("POST {OPEN_AGENT_COMPLETE_PATH} HTTP/1.1")
        );
        assert!(headers
            .lines()
            .any(|line| line.split_once(": ").is_some_and(|(key, value)| {
                key.eq_ignore_ascii_case("x-cma-runtime-token") && value == token
            })));
        let request: OpenAgentCompleteRequest = serde_json::from_str(body).unwrap();
        expected.authority_fence = fence;
        assert_eq!(request, expected);
        let key = request.request.rt_op_id;
        if attempt == 0 {
            assert!(recorded.insert(key, receipt.clone()).is_none());
            stream.shutdown().await.unwrap();
            continue;
        }
        let mut replay = recorded.get(&key).unwrap().clone();
        let (status, body) = match attempt {
            1 => (
                "409 Conflict",
                serde_json::to_vec(&MutationRefusal::StaleFence { current_fence: 8 }).unwrap(),
            ),
            2 => ("200 OK", b"malformed".to_vec()),
            3 => {
                replay.resources.agent_id = AgentSlot::new("different-agent");
                (
                    "200 OK",
                    serde_json::to_vec(&FencedReceipt::new(fence, replay)).unwrap(),
                )
            }
            _ => (
                "200 OK",
                serde_json::to_vec(&FencedReceipt::new(fence, replay)).unwrap(),
            ),
        };
        let headers = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        stream.write_all(&body).await.unwrap();
        stream.shutdown().await.unwrap();
    }
    assert_eq!(recorded.len(), 1);
    recorded.into_values().next().unwrap()
}

#[path = "native_caller_witness_tests.rs"]
mod caller_witness;
