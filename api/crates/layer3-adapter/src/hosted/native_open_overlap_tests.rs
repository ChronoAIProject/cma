//! Real nested HTTP/WebSocket traffic verifies the preparation/authorization boundary.
use super::*;
use crate::hosted::{HostedControlTransport, HostedMutation, HostedMutationReceipt};
use crate::wire::v4::{OpenAgentCompleteRequest, OpenAgentCompleteResponse};

#[path = "native_open_receiver_tests.rs"]
mod receiver;

async fn fixture(transport_mode: NativeRuntimeTransport) -> Fixture {
    let fixture = Fixture::start(Mode::Persistent, transport_mode).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    fixture
        .transport
        .exchange(&handle(), RequestFrame::Resources)
        .await
        .unwrap();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    fixture
}

fn launch() -> OpenAgentCompleteRequest {
    let (mut request, _) = super::super::super::open::open_fixture();
    request.authority_fence = 9;
    let provenance = request.provenance.as_mut().unwrap();
    provenance.originating_fence = 9;
    provenance.runtime.sandbox_id = "sandbox-one".into();
    request.request.resources.agent_id = AgentSlot::new("agent-a");
    request
}

fn start(fixture: &Fixture) -> tokio::task::JoinHandle<crate::Result<OpenAgentCompleteResponse>> {
    let transport = fixture.transport.clone();
    tokio::spawn(async move {
        let receipt = transport
            .exchange_mutation(&handle(), &HostedMutation::OpenComplete(launch()))
            .await?;
        let HostedMutationReceipt::OpenComplete(receipt) = receipt else {
            panic!("expected OpenComplete receipt");
        };
        Ok(receipt)
    })
}

async fn await_open_request(fixture: &Fixture) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.requests.lock().unwrap().len() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("OpenComplete reaches the held receiver");
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
    let requests = fixture.state.requests.lock().unwrap();
    assert!(requests[1].contains(&launch().request.rt_op_id));
    assert!(requests
        .iter()
        .all(|request| !request.to_ascii_lowercase().contains("upgrade: websocket")));
}

#[tokio::test]
async fn native_open_sends_websocket_only_after_receipt() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        let fixture = fixture(mode).await;
        let opening = start(&fixture);
        await_open_request(&fixture).await;
        assert!(!opening.is_finished());
        fixture.state.hold_response.store(false, Ordering::SeqCst);
        let receipt = opening.await.unwrap().unwrap();
        assert_eq!(receipt.authority_fence, 9);
        assert_eq!(receipt.receipt.rt_op_id, launch().request.rt_op_id);
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
        let endpoint = fixture.endpoint().await;
        let observations = fixture.state.pod_reads.load(Ordering::SeqCst);
        let mut socket = fixture
            .transport
            .connect(&endpoint, &receipt.receipt.resources.agent_id)
            .await
            .unwrap();
        assert!(fixture.state.pod_reads.load(Ordering::SeqCst) > observations);
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 3);
        socket.send(Message::Binary(vec![2, 4, 6])).await.unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::Binary(vec![2, 4, 6])
        );
        drop(socket);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn native_open_rechecks_replacement_after_receipt_before_websocket_credentials() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        let fixture = fixture(mode).await;
        let endpoint = fixture.endpoint().await;
        let opening = start(&fixture);
        await_open_request(&fixture).await;
        fixture.state.hold_response.store(false, Ordering::SeqCst);
        let receipt = opening.await.unwrap().unwrap();
        fixture.state.replaced.store(true, Ordering::SeqCst);
        assert!(matches!(
            fixture
                .transport
                .connect(&endpoint, &receipt.receipt.resources.agent_id)
                .await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
        fixture.transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn native_open_returns_its_receipt_before_a_failed_websocket_upgrade() {
    let fixture = fixture(NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .state
        .reject_next_upgrade
        .store(true, Ordering::SeqCst);
    let opening = start(&fixture);
    await_open_request(&fixture).await;
    // The pending mutation must settle without consuming the WebSocket fault.
    assert!(tokio::time::timeout(Duration::from_millis(30), async {
        while !opening.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .is_err());
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    let receipt = opening.await.unwrap().unwrap();
    assert_eq!(receipt.receipt.rt_op_id, launch().request.rt_op_id);
    let endpoint = fixture.endpoint().await;
    assert!(matches!(
        fixture
            .transport
            .connect(&endpoint, &receipt.receipt.resources.agent_id)
            .await,
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn native_open_lost_response_starts_no_websocket_and_is_never_replayed() {
    let fixture = fixture(NativeRuntimeTransport::KubernetesExec).await;
    let opening = start(&fixture);
    await_open_request(&fixture).await;
    fixture.state.fault.store(1, Ordering::SeqCst);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        opening.await.unwrap(),
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn native_open_cancellation_sends_no_websocket_credentials() {
    let fixture = fixture(NativeRuntimeTransport::KubernetesExec).await;
    let opening = start(&fixture);
    await_open_request(&fixture).await;
    opening.abort();
    let Err(cancelled) = opening.await else {
        panic!("opening was not cancelled");
    };
    assert!(cancelled.is_cancelled());
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn native_open_wrong_success_fence_refuses_before_websocket() {
    let fixture = fixture(NativeRuntimeTransport::KubernetesExec).await;
    let opening = start(&fixture);
    await_open_request(&fixture).await;
    fixture.state.fault.store(7, Ordering::SeqCst);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        opening.await.unwrap(),
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 2);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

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
                let retained = serve_open_replay(&listener, &token, expected, retained).await;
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

async fn serve_open_replay(
    listener: &tokio::net::TcpListener,
    token: &str,
    mut expected: crate::wire::v4::OpenAgentCompleteRequest,
    receipt: crate::wire::v4::OpenAgentCompleteReceipt,
) -> crate::wire::v4::OpenAgentCompleteReceipt {
    use crate::wire::v4::{MutationRefusal, OPEN_AGENT_COMPLETE_PATH};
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
