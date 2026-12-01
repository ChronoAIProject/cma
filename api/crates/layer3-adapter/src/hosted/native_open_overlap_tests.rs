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
