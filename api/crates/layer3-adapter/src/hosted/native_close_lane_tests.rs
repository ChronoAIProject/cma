use super::*;
use crate::hosted::{HostedControlTransport, HostedMutation, HostedMutationReceipt};
use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};
use crate::wire::v4::StopAgentPayload;
use native_pool::NativeHttpLane::{CloseAgent, Ownership};

const CLOSE_ID: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

pub(super) fn close_request(epoch: u64, sandbox_id: &str) -> HostedMutation {
    let (open, _) = super::super::super::open::open_fixture();
    let mut provenance = open.provenance.unwrap();
    provenance.originating_fence = epoch;
    provenance.runtime.sandbox_id = sandbox_id.into();
    HostedMutation::Stop(FencedRequest::new_v4(
        epoch,
        StopAgentPayload {
            rt_op_id: CLOSE_ID.into(),
            slot: AgentSlot::new("agent-1"),
        },
        provenance,
    ))
}

fn close_requests(fixture: &Fixture) -> usize {
    fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.contains(CLOSE_ID))
        .count()
}

#[tokio::test]
async fn close_lane_refuses_stale_authority_and_replaced_binding_after_checkout_wait() {
    for replace in [false, true] {
        let fixture =
            Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
        let transport = (*fixture.transport)
            .clone()
            .with_native_close_agent_lane(true);
        let runtime = handle();
        transport
            .bind_runtime(&runtime, "logical-sandbox")
            .await
            .unwrap();
        let endpoint = fixture.endpoint().await;
        let slot = transport
            .native_slot_for(&endpoint, CloseAgent)
            .await
            .unwrap();
        let held = transport
            .native_checkout(&endpoint, slot.clone())
            .await
            .unwrap();
        let incumbent = TestAuthority::new(7);
        let request = close_request(7, "logical-sandbox");
        let mut close = Box::pin(scope(
            incumbent.clone(),
            transport.exchange_mutation(&runtime, &request),
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::select! {
                result = &mut close => panic!("close bypassed its own connection lock: {result:?}"),
                _ = async {
                    while Arc::strong_count(&slot) <= 3 {
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
        })
        .await
        .expect("close queued behind the dedicated slot's lock");
        if replace {
            fixture.state.replaced.store(true, Ordering::SeqCst);
        } else {
            incumbent.revoke();
        }
        drop(held);
        assert!(tokio::time::timeout(Duration::from_secs(2), close)
            .await
            .unwrap()
            .is_err());
        assert_eq!(close_requests(&fixture), 0);
        assert_eq!(transport.runtime_capacity.available_requests(), 32);

        let successor = TestAuthority::new(8);
        let response = scope(
            successor,
            transport.exchange_mutation(&runtime, &close_request(8, "logical-sandbox")),
        )
        .await
        .unwrap();
        assert!(
            matches!(response, HostedMutationReceipt::Stop(receipt) if receipt.authority_fence == 8)
        );
        assert_eq!(close_requests(&fixture), 1);
        transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
    }
}

#[tokio::test]
async fn close_lane_cancellation_or_timeout_releases_permits_without_resend() {
    for timed_out in [false, true] {
        let fixture = Fixture::start(
            Mode::Persistent,
            NativeRuntimeTransport::KubernetesPortforward,
        )
        .await;
        let transport = (*fixture.transport)
            .clone()
            .with_native_close_agent_lane(true);
        fixture.state.hold_response.store(true, Ordering::SeqCst);
        let runtime = handle();
        transport
            .bind_runtime(&runtime, "logical-sandbox")
            .await
            .unwrap();
        let request = close_request(7, "logical-sandbox");
        let mut close = Box::pin(scope(
            TestAuthority::new(7),
            transport.exchange_mutation(&runtime, &request),
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::select! {
                result = &mut close => panic!("close returned while its response was held: {result:?}"),
                _ = async {
                    while close_requests(&fixture) == 0 {
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
        }).await.expect("close reached the receiver");
        assert_eq!(transport.runtime_capacity.available_requests(), 31);
        if timed_out {
            assert!(tokio::time::timeout(Duration::from_millis(20), close)
                .await
                .is_err());
        } else {
            drop(close);
        }
        assert_eq!(transport.runtime_capacity.available_requests(), 32);
        fixture.state.hold_response.store(false, Ordering::SeqCst);
        transport.retire(&handle()).await.unwrap();
        fixture.drained().await;
        assert_eq!(close_requests(&fixture), 1);
    }
}

#[tokio::test]
async fn close_lane_shares_the_physical_session_cap() {
    let (fixture, handles, mut held) = session_reserve::busy_fixture(1).await;
    let transport = (*fixture.transport)
        .clone()
        .with_native_close_agent_lane(true);
    let runtime = &handles[0];
    let endpoint = transport.endpoint(runtime).await.unwrap();
    let binding = transport.binding(runtime).await.unwrap();
    let request = close_request(7, &binding.sandbox_id);
    let authority = TestAuthority::new(7);
    // Retain the last slot with the existing ownership lane. Negotiation may
    // use it, but the close must still acquire its own slot within the cap.
    let ownership_slot = transport
        .native_slot_for_class(&endpoint, Ownership, RuntimeWorkloadClass::Control)
        .await
        .unwrap();
    let result = scope(authority, transport.exchange_mutation(runtime, &request)).await;
    let Err(AdapterError::RuntimeCapacity(failure)) = result else {
        panic!("expected typed native session refusal, got {result:?}");
    };
    assert_eq!(failure.reason, RuntimeCapacityReason::NativeHttpSessions);
    assert_eq!(failure.class, RuntimeWorkloadClass::Control);
    assert_eq!(failure.kind, RuntimePermitKind::Request);
    assert_eq!(transport.state.lock().await.native_http.len(), 16);
    assert!(held.try_join_next().is_none());
    assert_eq!(close_requests(&fixture), 0);
    assert_eq!(transport.runtime_capacity.available_requests(), 17);
    drop(ownership_slot);
    session_reserve::finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn stop_replay_keeps_a_successor_attachment_usable() {
    use super::super::super::open::{attachment_settings, open_fixture, serve_retained_open};
    use crate::wire::v4::{ControlRequest, ControlResponse, StopAgentReceipt};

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
                send_attachment_update(&mut socket, &successor.conversation_id).await;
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

#[tokio::test]
async fn invalidation_replays_retire_the_covered_bridge_and_preserve_a_successor() {
    for batch_fault in [false, true] {
        for covering_fence in [10, 11] {
            for successor_first in [false, true] {
                for replay_second in [false, true] {
                    tokio::time::timeout(
                        Duration::from_secs(15),
                        live_invalidation_replay(batch_fault, covering_fence, successor_first, replay_second),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        panic!("batch fault {batch_fault}, fence {covering_fence}, successor receipt first {successor_first}, second invalidation replay {replay_second} timed out")
                    });
                }
            }
        }
    }
}

async fn live_invalidation_replay(
    batch_fault: bool,
    covering_fence: u64,
    successor_first: bool,
    replay_second: bool,
) {
    use super::super::super::open::{attachment_settings, open_fixture, serve_retained_open};
    use crate::wire::v4::{
        AgentFault, AgentReopenOutcome, CredentialPlan, PurgeAgentSlotPayload,
        PurgeAgentSlotReceipt, ReopenAgent, RestoreAndReopenBatchPayload,
        RestoreAndReopenBatchReceipt,
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::start(
        Mode::Forward(listener.local_addr().unwrap()),
        NativeRuntimeTransport::KubernetesPortforward,
    )
    .await;
    let token = fixture.endpoint().await.control_token().unwrap().to_owned();
    let (open, opened) = open_fixture();
    let slot = opened.receipt.resources.agent_id.clone();
    let mut invalidation = open.provenance.clone().unwrap();
    invalidation.originating_fence = 8;
    invalidation.workspace_id = None;
    let cases = std::array::from_fn::<_, 4, _>(|index| {
        let fence = [8, 9, covering_fence, 13][index];
        let second = index == 1 || (index >= 2 && replay_second);
        let operation = if second { "b" } else { "d" }.repeat(64);
        let mut invalidation = invalidation.clone();
        if second {
            invalidation.originating_fence = 9;
        }
        if batch_fault {
            let request = FencedRequest::new_v4(
                fence,
                RestoreAndReopenBatchPayload {
                    rt_op_id: operation.clone(),
                    credential: CredentialPlan {
                        value: crate::RuntimeCredential::new("fixture"),
                        custody_generation: Some(1),
                        github_route: None,
                    },
                    pending_dir_tombstones: Vec::new(),
                    agents: vec![ReopenAgent {
                        agent_id: slot.clone(),
                        conversation_id: opened.receipt.conversation_id.clone(),
                        cwd: opened.receipt.resources.worktree_path.clone(),
                        home: opened.receipt.resources.home.clone(),
                        launch: open.request.launch.clone(),
                    }],
                },
                invalidation.clone(),
            );
            let response = FencedReceipt::new(
                fence,
                RestoreAndReopenBatchReceipt {
                    rt_op_id: operation.clone(),
                    agents: vec![AgentReopenOutcome::AgentFault(AgentFault {
                        agent_id: slot.clone(),
                        code: "fixture_fault".into(),
                        detail: "fixture".into(),
                    })],
                },
            );
            (
                HostedMutation::RestoreAndReopen(request),
                serde_json::to_value(&response).unwrap(),
                HostedMutationReceipt::RestoreAndReopen(response),
            )
        } else {
            let request = FencedRequest::new_v4(
                fence,
                PurgeAgentSlotPayload {
                    rt_op_id: operation.clone(),
                    slot: slot.clone(),
                    worktree: None,
                },
                invalidation.clone(),
            );
            let response = FencedReceipt::new(
                fence,
                PurgeAgentSlotReceipt {
                    rt_op_id: operation.clone(),
                    slot: slot.clone(),
                },
            );
            (
                HostedMutation::PurgeSlot(request),
                serde_json::to_value(&response).unwrap(),
                HostedMutationReceipt::PurgeSlot(response),
            )
        }
    });
    let successor_fence = if successor_first { 9 } else { 12 };
    let mut successor_open = open.clone();
    successor_open.authority_fence = successor_fence;
    successor_open
        .provenance
        .as_mut()
        .unwrap()
        .originating_fence = successor_fence;
    successor_open.request.rt_op_id = "e".repeat(64);
    let mut successor_opened = opened.clone();
    successor_opened.authority_fence = successor_fence;
    successor_opened.receipt.rt_op_id = successor_open.request.rt_op_id.clone();
    successor_opened.receipt.resources.branch =
        format!("cma/worktree-{}", successor_open.request.rt_op_id);

    let replies = std::array::from_fn::<_, 4, _>(|index| cases[index].1.clone());
    let first = opened.clone();
    let successor = successor_opened.clone();
    let (tested, hold_successor) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        use runtime_fixture::serve_response;

        serve_response(&listener, &serde_json::to_value(&first).unwrap()).await;
        let mut predecessor = serve_retained_open(&listener, &token, &first.receipt).await;
        serve_response(&listener, &replies[0]).await;
        serve_response(&listener, &replies[1]).await;
        send_attachment_update(&mut predecessor, &first.receipt.conversation_id).await;
        if successor_first {
            serve_response(&listener, &serde_json::to_value(&successor).unwrap()).await;
        }
        serve_response(&listener, &replies[2]).await;
        assert!(matches!(
            predecessor.next().await,
            Some(Ok(Message::Close(_)))
        ));

        if !successor_first {
            serve_response(&listener, &serde_json::to_value(&successor).unwrap()).await;
        }
        let mut successor_link = serve_retained_open(&listener, &token, &successor.receipt).await;
        serve_response(&listener, &replies[3]).await;
        send_attachment_update(&mut successor_link, &successor.receipt.conversation_id).await;
        hold_successor.await.unwrap();
    });

    let transport = fixture.transport.as_ref();
    let runtime = handle();
    transport
        .bind_runtime(&runtime, "logical-sandbox")
        .await
        .unwrap();
    let key = (runtime.clone(), slot.clone());
    let conversation = opened.receipt.conversation_id.0.as_ref();
    let attach = |fence, updates| {
        transport.attach_agent(
            &runtime,
            &slot,
            fence,
            conversation,
            &opened.receipt.resources.worktree_path,
            attachment_settings(),
            updates,
        )
    };
    assert_eq!(
        transport
            .exchange_mutation(&runtime, &HostedMutation::OpenComplete(open))
            .await
            .unwrap(),
        HostedMutationReceipt::OpenComplete(opened.clone())
    );
    let (updates, mut received) = tokio::sync::mpsc::channel(8);
    let old_channel = attach(10, updates).await.unwrap();
    let predecessor = transport.state.lock().await.links[&key].clone();
    assert_eq!(predecessor.authority_fence, Some(10));
    for cursor in 1..=3 {
        acknowledge_output(&mut received, cursor).await;
    }
    for (request, _, receipt) in &cases[..2] {
        assert_eq!(
            &transport
                .exchange_mutation(&runtime, request)
                .await
                .unwrap(),
            receipt
        );
        let state = transport.state.lock().await;
        assert!(!state.attachment_receipts.contains_key(&key));
        assert_eq!(state.links[&key].id, predecessor.id);
        assert!(!predecessor.relay.is_finished());
    }
    acknowledge_output(&mut received, 4).await;
    let successor_mutation = HostedMutation::OpenComplete(successor_open);
    let successor_receipt = HostedMutationReceipt::OpenComplete(successor_opened);
    if successor_first {
        assert_eq!(
            transport
                .exchange_mutation(&runtime, &successor_mutation)
                .await
                .unwrap(),
            successor_receipt
        );
        assert_eq!(transport.state.lock().await.links[&key].id, predecessor.id);
    }

    let (request, _, receipt) = &cases[2];
    assert_eq!(
        &transport
            .exchange_mutation(&runtime, request)
            .await
            .unwrap(),
        receipt
    );
    assert!(!transport.state.lock().await.links.contains_key(&key));
    assert!(predecessor
        .bridge
        .send(&json!({"jsonrpc":"2.0", "method":"fixture"}))
        .await
        .is_err());
    assert!(received.recv().await.is_none());
    while !predecessor.reader.is_finished() || !predecessor.relay.is_finished() {
        tokio::task::yield_now().await;
    }
    drop(old_channel);

    if !successor_first {
        assert_eq!(
            transport
                .exchange_mutation(&runtime, &successor_mutation)
                .await
                .unwrap(),
            successor_receipt
        );
    }
    let (updates, mut received) = tokio::sync::mpsc::channel(8);
    let successor_channel = attach(successor_fence, updates).await.unwrap();
    let successor = transport.state.lock().await.links[&key].clone();
    for cursor in 1..=3 {
        acknowledge_output(&mut received, cursor).await;
    }
    let (request, _, receipt) = &cases[3];
    assert_eq!(
        &transport
            .exchange_mutation(&runtime, request)
            .await
            .unwrap(),
        receipt
    );
    acknowledge_output(&mut received, 4).await;
    assert_eq!(transport.state.lock().await.links[&key].id, successor.id);
    assert!(!successor.relay.is_finished());
    tested.send(()).unwrap();
    server.await.unwrap();
    transport.retire(&runtime).await.unwrap();
    drop(successor_channel);
    fixture.drained().await;
}

async fn send_attachment_update(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    conversation: &crate::ConversationId,
) {
    let mut output = vec![0x04];
    output.extend_from_slice(uuid::Uuid::from_u128(1).as_bytes());
    output.extend_from_slice(&4u64.to_be_bytes());
    output.extend(
        serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": conversation,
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
        panic!("attachment did not acknowledge output");
    };
    assert_eq!(ack[0], 0x05);
    assert_eq!(&ack[17..], &4u64.to_be_bytes());
}

#[tokio::test]
async fn cancelled_fault_batch_retires_every_displaced_attachment() {
    tokio::time::timeout(Duration::from_secs(15), async {
        exercise_cancelled_fault_batch().await;
    })
    .await
    .expect("fault batch teardown timed out");
}

async fn exercise_cancelled_fault_batch() {
    use super::super::super::binding::{AttachmentClosePause, ATTACHMENT_CLOSE_PAUSE};
    use super::super::super::open::{attachment_settings, open_fixture, serve_retained_open};
    use crate::wire::v4::{
        AgentFault, AgentReopenOutcome, CredentialPlan, ReopenAgent, RestoreAndReopenBatchPayload,
        RestoreAndReopenBatchReceipt,
    };
    use runtime_fixture::serve_response;

    let (first_open, first_receipt) = open_fixture();
    let mut second_open = first_open.clone();
    let mut second_receipt = first_receipt.clone();
    second_open.request.resources.agent_id = AgentSlot::new("agent-2");
    second_open.request.rt_op_id = "b".repeat(64);
    second_receipt.receipt.rt_op_id = second_open.request.rt_op_id.clone();
    second_receipt.receipt.resources.agent_id = second_open.request.resources.agent_id.clone();
    second_receipt.receipt.resources.home = "/home/.cma/agents/agent-2/home".into();
    second_receipt.receipt.resources.branch =
        format!("cma/worktree-{}", second_open.request.rt_op_id);
    let fixtures = [(first_open, first_receipt), (second_open, second_receipt)];

    let mut provenance = fixtures[0].0.provenance.clone().unwrap();
    provenance.originating_fence = 8;
    provenance.workspace_id = None;
    let operation = "d".repeat(64);
    let request = HostedMutation::RestoreAndReopen(FencedRequest::new_v4(
        8,
        RestoreAndReopenBatchPayload {
            rt_op_id: operation.clone(),
            credential: CredentialPlan {
                value: crate::RuntimeCredential::new("fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
            pending_dir_tombstones: Vec::new(),
            agents: fixtures
                .iter()
                .map(|(open, reply)| ReopenAgent {
                    agent_id: open.request.resources.agent_id.clone(),
                    conversation_id: reply.receipt.conversation_id.clone(),
                    cwd: reply.receipt.resources.worktree_path.clone(),
                    home: reply.receipt.resources.home.clone(),
                    launch: open.request.launch.clone(),
                })
                .collect(),
        },
        provenance,
    ));
    let response = FencedReceipt::new(
        8,
        RestoreAndReopenBatchReceipt {
            rt_op_id: operation,
            agents: fixtures
                .iter()
                .map(|(open, _)| {
                    AgentReopenOutcome::AgentFault(AgentFault {
                        agent_id: open.request.resources.agent_id.clone(),
                        code: "fixture_fault".into(),
                        detail: "fixture".into(),
                    })
                })
                .collect(),
        },
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::start(
        Mode::Forward(listener.local_addr().unwrap()),
        NativeRuntimeTransport::KubernetesPortforward,
    )
    .await;
    let token = fixture.endpoint().await.control_token().unwrap().to_owned();
    let remote_fixtures = fixtures.clone();
    let (later_closed, observe_later) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut sockets = Vec::new();
        for (_, receipt) in remote_fixtures {
            serve_response(&listener, &serde_json::to_value(&receipt).unwrap()).await;
            sockets.push(serve_retained_open(&listener, &token, &receipt.receipt).await);
        }
        serve_response(&listener, &serde_json::to_value(response).unwrap()).await;
        let mut later = sockets.pop().unwrap();
        assert!(matches!(later.next().await, Some(Ok(Message::Close(_)))));
        later_closed.send(()).unwrap();
        let mut first = sockets.pop().unwrap();
        assert!(matches!(first.next().await, Some(Ok(Message::Close(_)))));
    });

    let transport = Arc::clone(&fixture.transport);
    let runtime = handle();
    transport
        .bind_runtime(&runtime, "logical-sandbox")
        .await
        .unwrap();
    let mut links = Vec::new();
    for (open, receipt) in fixtures {
        assert_eq!(
            transport
                .exchange_mutation(&runtime, &HostedMutation::OpenComplete(open))
                .await
                .unwrap(),
            HostedMutationReceipt::OpenComplete(receipt.clone())
        );
        let (updates, mut received) = tokio::sync::mpsc::channel(8);
        let slot = &receipt.receipt.resources.agent_id;
        let channel = transport
            .attach_agent(
                &runtime,
                slot,
                7,
                &receipt.receipt.conversation_id.0,
                &receipt.receipt.resources.worktree_path,
                attachment_settings(),
                updates,
            )
            .await
            .unwrap();
        for cursor in 1..=3 {
            acknowledge_output(&mut received, cursor).await;
        }
        let link = transport.state.lock().await.links[&(runtime.clone(), slot.clone())].clone();
        links.push((link, channel, received));
    }
    let pause = Arc::new(AttachmentClosePause {
        link_id: links[0].0.id,
        reached: tokio::sync::Notify::new(),
        resume: tokio::sync::Notify::new(),
    });
    let closing = tokio::spawn(ATTACHMENT_CLOSE_PAUSE.scope(Arc::clone(&pause), {
        let transport = Arc::clone(&transport);
        let runtime = runtime.clone();
        async move { transport.exchange_mutation(&runtime, &request).await }
    }));
    pause.reached.notified().await;
    assert!(transport.state.lock().await.links.is_empty());
    closing.abort();
    assert!(closing.await.unwrap_err().is_cancelled());
    observe_later.await.unwrap();
    assert!(!links[0].0.relay.is_finished());
    assert!(links[1].2.recv().await.is_none());
    pause.resume.notify_one();
    server.await.unwrap();
    for (link, _channel, mut received) in links {
        assert!(received.recv().await.is_none());
        assert!(link
            .bridge
            .send(&json!({"jsonrpc":"2.0", "method":"fixture"}))
            .await
            .is_err());
        while !link.reader.is_finished() || !link.relay.is_finished() {
            tokio::task::yield_now().await;
        }
    }
    transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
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
