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
    let opening = start(&fixture);
    await_open_request(&fixture).await;
    fixture
        .state
        .reject_next_upgrade
        .store(true, Ordering::SeqCst);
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
                let retained =
                    super::cases::serve_open_replay(&listener, &token, expected, retained).await;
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
async fn attachment_replay_keeps_stream_and_exact_home_through_acknowledged_output() {
    use super::super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    use super::runtime_fixture::{
        assert_acknowledged_cursor, serve_response, serve_response_with_status,
    };
    use crate::hosted::hosted_control_transport::with_mutation_home;
    use crate::hosted::provider_http::serve_retained_attachment;
    use crate::wire::v4::{
        ControlResponse, CredentialPlan, MutationRefusal, PrepareAgentResourcesPayload,
        PrepareAgentResourcesReceipt, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
    };

    tokio::time::timeout(Duration::from_secs(30), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fixture = Fixture::start(
            Mode::Forward(listener.local_addr().unwrap()),
            NativeRuntimeTransport::KubernetesPortforward,
        )
        .await;
        let token = fixture.endpoint().await.control_token().unwrap().to_owned();
        let (open, mut opened) = super::super::super::open::open_fixture();
        let configured_home = "/configured-home";
        for path in [
            &mut opened.receipt.resources.worktree_path,
            &mut opened.receipt.resources.home,
        ] {
            *path = path.replacen("/home/", &format!("{configured_home}/"), 1);
        }
        let stream = uuid::Uuid::from_u128(1);
        let prepare = FencedRequest::new_v4(
            7,
            PrepareAgentResourcesPayload {
                rt_op_id: open.request.rt_op_id.clone(),
                credential: CredentialPlan {
                    github_public_only: false,
                    value: crate::RuntimeCredential::new("fixture"),
                    custody_generation: Some(1),
                    github_route: None,
                },
                resources: open.request.resources.clone(),
                conversation_id: opened.receipt.conversation_id.clone(),
                launch: open.request.launch.clone(),
            },
            open.provenance.clone().unwrap(),
        );
        let prepared = FencedReceipt::new(
            7,
            PrepareAgentResourcesReceipt {
                rt_op_id: prepare.request.rt_op_id.clone(),
                resources: opened.receipt.resources.clone(),
                conversation_id: opened.receipt.conversation_id.clone(),
                output_stream_id: stream,
            },
        );
        let wrap =
            |value| serde_json::to_value(ControlResponse::PrepareAgentResources(value)).unwrap();
        let mut conflicting = prepared.clone();
        conflicting.receipt.output_stream_id = uuid::Uuid::from_u128(2);
        let mut foreign_worktree = prepared.clone();
        foreign_worktree
            .receipt
            .resources
            .worktree_path
            .insert_str(0, "/foreign");
        let mut foreign_home = opened.clone();
        foreign_home
            .receipt
            .resources
            .home
            .insert_str(0, "/foreign");
        let mut successor = prepare.clone();
        successor.authority_fence = 8;
        successor.request.rt_op_id = "e".repeat(64);
        let mut successor_receipt = conflicting.clone();
        successor_receipt.authority_fence = successor.authority_fence;
        successor_receipt.receipt.rt_op_id = successor.request.rt_op_id.clone();
        let responses = [
            wrap(prepared.clone()),
            wrap(conflicting),
            wrap(foreign_worktree),
            serde_json::to_value(foreign_home).unwrap(),
        ];
        let mut successor_open = opened.receipt.clone();
        successor_open.rt_op_id = successor.request.rt_op_id.clone();
        let delayed_receipt = HostedMutationReceipt::PrepareResources(prepared.clone());
        let first = opened.receipt.clone();
        let purge = PurgeAgentSlotPayload {
            rt_op_id: "f".repeat(64),
            slot: first.resources.agent_id.clone(),
            worktree: None,
        };
        let purged = FencedReceipt::new(
            8,
            PurgeAgentSlotReceipt {
                rt_op_id: purge.rt_op_id.clone(),
                slot: purge.slot.clone(),
            },
        );
        let server = tokio::spawn(async move {
            serve_response(&listener, &wrap(prepared)).await;
            let first_socket =
                serve_retained_attachment(&listener, &token, &first, stream, true).await;
            for reply in responses {
                serve_response(&listener, &reply).await;
            }
            let stale =
                serde_json::to_value(MutationRefusal::StaleFence { current_fence: 8 }).unwrap();
            for _ in 0..=ATTACHMENT_OPERATION_HISTORY {
                serve_response_with_status(&listener, "409 Conflict", &stale).await;
            }
            serve_response(&listener, &wrap(successor_receipt.clone())).await;
            let next = serve_retained_attachment(
                &listener,
                &token,
                &successor_open,
                successor_receipt.receipt.output_stream_id,
                true,
            )
            .await;
            serve_response(&listener, &serde_json::to_value(purged).unwrap()).await;
            (first_socket, next)
        });
        let transport = fixture.transport.as_ref();
        let handle = handle();
        transport
            .bind_runtime(&handle, "logical-sandbox")
            .await
            .unwrap();
        let exchange = |mutation| {
            with_mutation_home(
                &handle,
                configured_home,
                transport.exchange_mutation(&handle, mutation),
            )
        };
        let provenance = prepare.provenance.clone().unwrap();
        let operation = prepare.request.rt_op_id.clone();
        let prepared_mutation = HostedMutation::PrepareResources(prepare.clone());
        let invalid_home = HostedMutation::OpenComplete(open);
        let successor = HostedMutation::PrepareResources(successor);
        exchange(&prepared_mutation).await.unwrap();
        let key = (handle.clone(), opened.receipt.resources.agent_id.clone());
        let conversation = opened.receipt.conversation_id.0.as_ref();
        let cwd = &opened.receipt.resources.worktree_path;
        let attach = |fence, updates| {
            transport.attach_agent(
                &handle,
                &key.1,
                fence,
                conversation,
                cwd,
                super::super::super::open::attachment_settings(),
                updates,
            )
        };
        let (updates, mut received) = tokio::sync::mpsc::channel(8);
        let original = attach(7, updates).await.unwrap();
        for cursor in 1..=3 {
            assert_acknowledged_cursor(&mut received, stream, cursor).await;
        }
        let (identity, original_pin) = transport
            .attachment_identity(&key, 7, conversation)
            .await
            .unwrap();
        assert_eq!(identity.unwrap().stream_id, Some(stream));
        let original_pin = original_pin.unwrap();
        let bridge = transport.state.lock().await.links[&key].bridge.clone();
        let mut progress = bridge.output_progress().await.unwrap();
        drop(progress.wait_for(|cursor| *cursor == 3).await.unwrap());
        for (mutation, succeeds) in [
            (&prepared_mutation, true),
            (&prepared_mutation, false),
            (&prepared_mutation, false),
            (&invalid_home, false),
        ] {
            assert_eq!(exchange(mutation).await.is_ok(), succeeds);
            let (identity, pin) = transport
                .attachment_identity(&key, 7, conversation)
                .await
                .unwrap();
            assert_eq!(identity.unwrap().stream_id, Some(stream));
            assert!(Arc::ptr_eq(&pin.unwrap(), &original_pin));
            assert!(Arc::ptr_eq(
                &transport.state.lock().await.links[&key].bridge,
                &bridge
            ));
            assert_eq!(*progress.borrow(), 3);
        }
        for attempt in 0..=ATTACHMENT_OPERATION_HISTORY {
            let mut refused = prepare.clone();
            refused.request.rt_op_id = format!("{attempt:064x}");
            // All attempts have the same origin as the accepted attachment.
            // The typed refusal proves these requests never reached admission.
            let refused = HostedMutation::PrepareResources(refused);
            assert!(matches!(
                with_mutation_home(
                    &handle,
                    configured_home,
                    transport.exchange_mutation(&handle, &refused),
                )
                .await,
                Err(AdapterError::StaleFence { current_fence: 8 })
            ));
        }
        let before_attach = transport
            .attachment_mutation(&handle, &prepared_mutation, &provenance, &operation)
            .await
            .unwrap();
        let after_attach = transport
            .attachment_mutation(&handle, &prepared_mutation, &provenance, &operation)
            .await
            .unwrap();
        exchange(&successor).await.unwrap();
        transport
            .remember_attachment_receipts(&handle, &provenance, before_attach, &delayed_receipt)
            .await
            .unwrap();
        let (updates, mut received) = tokio::sync::mpsc::channel(8);
        let replacement = attach(8, updates).await.unwrap();
        for cursor in 1..=3 {
            assert_acknowledged_cursor(&mut received, uuid::Uuid::from_u128(2), cursor).await;
        }
        transport
            .remember_attachment_receipts(&handle, &provenance, after_attach, &delayed_receipt)
            .await
            .unwrap();
        let (identity, _) = transport
            .attachment_identity(&key, 8, conversation)
            .await
            .unwrap();
        assert_eq!(identity.unwrap().stream_id, Some(uuid::Uuid::from_u128(2)));
        let purge = HostedMutation::PurgeSlot(FencedRequest::new_v4(8, purge, provenance));
        assert!(matches!(
            exchange(&purge).await.unwrap(),
            HostedMutationReceipt::PurgeSlot(_)
        ));
        assert!(transport
            .attachment_identity(&key, 8, conversation)
            .await
            .is_err());
        assert!(!transport.state.lock().await.links.contains_key(&key));
        let sockets = server.await.unwrap();
        transport.retire(&handle).await.unwrap();
        drop((sockets, original, replacement));
        fixture.drained().await;
    })
    .await
    .unwrap();
}
