use super::*;
use crate::hosted::live::{HostedControlTransport, HostedMutation, HostedMutationReceipt};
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
    let (fixture, handles, mut held) = session_reserve::busy_fixture(4).await;
    let transport = (*fixture.transport)
        .clone()
        .with_native_close_agent_lane(true);
    let runtime = &handles[0];
    let endpoint = transport.endpoint(runtime).await.unwrap();
    let binding = transport.binding(runtime).await.unwrap();
    let request = close_request(7, &binding.sandbox_id);
    let authority = TestAuthority::new(7);
    // Occupy all 4 remaining sessions with real live Ownership connections on
    // the wire (12 held Control + 4 live Ownership = 16 simultaneous live
    // sessions). Pin handles[0]'s live Ownership lane so negotiation may reuse
    // it, while CloseAgent must still acquire its own slot within the cap.
    session_reserve::challenge(
        &fixture,
        &endpoint,
        Ownership,
        RuntimeWorkloadClass::Control,
    )
    .await
    .unwrap()
    .recycle()
    .await
    .unwrap();
    let ownership_slot = transport
        .native_slot_for_class(&endpoint, Ownership, RuntimeWorkloadClass::Control)
        .await
        .unwrap();
    let mut held_ownership = Vec::new();
    for handle in &handles[1..4] {
        let ep = transport.endpoint(handle).await.unwrap();
        let response =
            session_reserve::challenge(&fixture, &ep, Ownership, RuntimeWorkloadClass::Control)
                .await
                .unwrap();
        assert!(response.status.is_success());
        held_ownership.push(response);
    }
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert_eq!(transport.native_sessions.allocated_count(), 16);
    assert_eq!(transport.state.lock().await.native_http.len(), 16);
    assert_eq!(transport.runtime_capacity.available_requests(), 20);

    let result = scope(authority, transport.exchange_mutation(runtime, &request)).await;
    let Err(AdapterError::RuntimeCapacity(failure)) = result else {
        panic!("expected typed native session refusal, got {result:?}");
    };
    assert_eq!(failure.reason, RuntimeCapacityReason::NativeHttpSessions);
    assert_eq!(failure.class, RuntimeWorkloadClass::Control);
    assert_eq!(failure.kind, RuntimePermitKind::Request);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 16);
    assert_eq!(transport.native_sessions.peak_allocated(), 16);
    assert_eq!(transport.state.lock().await.native_http.len(), 16);
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    assert!(held.try_join_next().is_none());
    assert_eq!(close_requests(&fixture), 0);
    assert_eq!(transport.runtime_capacity.available_requests(), 20);

    // Completing one live Ownership session frees an evictable slot so the
    // CloseAgent lane opens within the 16-session physical ceiling and succeeds.
    held_ownership.pop().unwrap().recycle().await.unwrap();
    let recovery = tokio::spawn({
        let transport = transport.clone();
        let runtime = runtime.clone();
        let request = request.clone();
        async move {
            scope(
                TestAuthority::new(7),
                transport.exchange_mutation(&runtime, &request),
            )
            .await
        }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while close_requests(&fixture) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("CloseAgent reached the wire once a live Ownership session completed");
    assert_eq!(close_requests(&fixture), 1);
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        2
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    assert!(transport.native_sessions.peak_allocated() <= native_pool::MAX_HTTP_SESSIONS);
    assert!(held.try_join_next().is_none());

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    let response = tokio::time::timeout(Duration::from_secs(3), recovery)
        .await
        .expect("CloseAgent completed after releasing held responses")
        .unwrap()
        .unwrap();
    assert!(
        matches!(response, HostedMutationReceipt::Stop(receipt) if receipt.authority_fence == 7)
    );
    for response in held_ownership {
        response.recycle().await.unwrap();
    }
    drop(ownership_slot);
    session_reserve::finish(&fixture, handles, held).await;
    wait_physical_sessions_drained(&fixture).await;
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

async fn check_warm_slot_removal(
    mode: NativeRuntimeTransport,
    scoped: bool,
    purge: bool,
    wait: bool,
    change_controller: bool,
) {
    let fixture = Fixture::start(Mode::Persistent, mode).await;
    let transport = (*fixture.transport)
        .clone()
        .with_native_close_agent_lane(scoped);
    let runtime = handle();
    transport
        .bind_native_runtime(&runtime, "logical-sandbox", &"a".repeat(64))
        .await
        .unwrap();
    let owner = TestAuthority::new(7);
    let send = async |request: &HostedMutation| {
        let delivery = transport.exchange_mutation(&runtime, request);
        if scoped {
            scope(owner.clone(), delivery).await
        } else {
            delivery.await
        }
    };
    let first = close_request(7, "logical-sandbox");
    let op_id = "e".repeat(64);
    let HostedMutation::Stop(mut stop) = first else {
        unreachable!()
    };
    stop.request.rt_op_id = op_id.clone();
    let request = if purge {
        HostedMutation::PurgeSlot(FencedRequest::new_v4(
            stop.authority_fence,
            crate::wire::v4::PurgeAgentSlotPayload {
                rt_op_id: op_id.clone(),
                slot: stop.request.slot,
                worktree: None,
            },
            stop.provenance.unwrap(),
        ))
    } else {
        HostedMutation::Stop(stop)
    };
    let endpoint = transport.endpoint(&runtime).await.unwrap();
    let lane = if scoped {
        CloseAgent
    } else {
        native_pool::NativeHttpLane::Control
    };
    // Warm precisely the lane the held checkout is about to acquire.
    // CloseAgent checks the scoped authority even for this warm-up exchange.
    scope(
        owner.clone(),
        super::session_reserve::challenge(&fixture, &endpoint, lane, RuntimeWorkloadClass::Control),
    )
    .await
    .unwrap()
    .recycle()
    .await
    .unwrap();
    let slot = transport.native_slot_for(&endpoint, lane).await.unwrap();
    let held = transport
        .native_checkout(&endpoint, slot.clone())
        .await
        .unwrap();
    assert!(
        held.connection.is_some(),
        "expected a warm {mode:?} connection (scoped={scoped}, purge={purge})"
    );
    let mut pending = Box::pin(send(&request));
    if wait {
        let references = Arc::strong_count(&slot);
        tokio::time::timeout(Duration::from_secs(3), async {
            tokio::select! {
                result = &mut pending => panic!("mutation bypassed its held checkout: {result:?}"),
                _ = async {
                    while Arc::strong_count(&slot) == references {
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
        })
        .await
        .expect("slot mutation entered checkout");
    }
    fixture
        .state
        .wrong_owner
        .store(change_controller, Ordering::SeqCst);
    held.recycle().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(3), pending)
        .await
        .unwrap();
    let deliveries = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.contains(&op_id))
        .count();
    if change_controller {
        assert!(
            matches!(result, Err(AdapterError::Unavailable(ref detail)) if detail.contains("no owned Pod")),
            "changed controller must refuse the slot mutation: {result:?}"
        );
        assert_eq!(deliveries, 0);
    } else {
        match (purge, result.unwrap()) {
            (false, HostedMutationReceipt::Stop(reply)) => {
                assert_eq!(reply.authority_fence, 7);
                assert_eq!(reply.receipt.rt_op_id, op_id);
                assert_eq!(reply.receipt.slot.as_str(), "agent-1");
                assert_eq!(reply.receipt.live_processes, 0);
            }
            (true, HostedMutationReceipt::PurgeSlot(reply)) => {
                assert_eq!(reply.authority_fence, 7);
                assert_eq!(reply.receipt.rt_op_id, op_id);
                assert_eq!(reply.receipt.slot.as_str(), "agent-1");
            }
            (_, reply) => panic!("wrong slot mutation receipt: {reply:?}"),
        }
        assert_eq!(deliveries, 1);
    }
    assert_eq!(transport.runtime_capacity.available_requests(), 32);
    transport.retire(&runtime).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn warm_stop_and_purge_recheck_the_named_controller_after_checkout() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        for scoped in [false, true] {
            for purge in [false, true] {
                for wait in [false, true] {
                    for change_controller in [true, false] {
                        check_warm_slot_removal(mode, scoped, purge, wait, change_controller).await;
                    }
                }
            }
        }
    }
}
