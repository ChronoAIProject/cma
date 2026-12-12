//! Exercise the provider's original reservations, typed replies and fenced lookup on one boot.
use super::super::discovery::AttachmentMutation;
use super::*;
use crate::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use crate::wire::v4::*;

struct Fixture {
    transport: ProviderHostedControlTransport,
    handle: RuntimeHandle,
    agent: ReopenAgent,
    proof: MutationProvenance,
}

type Exchange = (HostedMutation, HostedMutationReceipt);

impl Fixture {
    fn new() -> Self {
        let (open, opened) = super::super::open::open_fixture();
        let resources = opened.receipt.resources;
        let mut proof = open.provenance.unwrap();
        proof.runtime.home_identity = "a".repeat(43);
        Self {
            transport: ProviderHostedControlTransport::for_retained_opensandbox(
                SandboxClient::new("http://localhost", "fixture"),
            )
            .unwrap(),
            handle: RuntimeHandle::new("runtime-one"),
            agent: ReopenAgent {
                agent_id: resources.agent_id,
                conversation_id: opened.receipt.conversation_id,
                cwd: resources.worktree_path,
                home: resources.home,
                launch: open.request.launch,
            },
            proof,
        }
    }

    fn reopened(&self) -> Reopened {
        Reopened {
            agent_id: self.agent.agent_id.clone(),
            conversation_id: self.agent.conversation_id.clone(),
        }
    }

    fn restore(&self, origin: u64, authority: u64, id: &str, fault: bool) -> Exchange {
        let mut batch = super::retirement::retained_reopen_request();
        batch.authority_fence = authority;
        batch.provenance.as_mut().unwrap().originating_fence = origin;
        batch.request.rt_op_id = id.into();
        batch.request.agents.push(self.agent.clone());
        let outcome = if fault {
            AgentReopenOutcome::AgentFault(AgentFault {
                agent_id: self.agent.agent_id.clone(),
                code: "agent_fault".into(),
                detail: "test".into(),
            })
        } else {
            AgentReopenOutcome::Reopened(self.reopened())
        };
        (
            HostedMutation::RestoreAndReopen(batch),
            HostedMutationReceipt::RestoreAndReopen(FencedReceipt::new(
                authority,
                RestoreAndReopenBatchReceipt {
                    rt_op_id: id.into(),
                    agents: vec![outcome],
                },
            )),
        )
    }

    fn restart(&self, origin: u64, authority: u64, id: &str) -> Exchange {
        let mut proof = self.proof.clone();
        proof.originating_fence = origin;
        (
            HostedMutation::Restart(FencedRequest::new_v4(
                authority,
                RestartAgentPayload {
                    rt_op_id: id.into(),
                    agent: self.agent.clone(),
                },
                proof,
            )),
            HostedMutationReceipt::Restart(FencedReceipt::new(
                authority,
                RestartAgentReceipt {
                    rt_op_id: id.into(),
                    reopened: self.reopened(),
                },
            )),
        )
    }

    fn purge(&self, origin: u64, authority: u64, id: &str) -> Exchange {
        let mut proof = self.proof.clone();
        proof.originating_fence = origin;
        let slot = self.agent.agent_id.clone();
        (
            HostedMutation::PurgeSlot(FencedRequest::new_v4(
                authority,
                PurgeAgentSlotPayload {
                    rt_op_id: id.into(),
                    slot: slot.clone(),
                    worktree: None,
                },
                proof,
            )),
            HostedMutationReceipt::PurgeSlot(FencedReceipt::new(
                authority,
                PurgeAgentSlotReceipt {
                    rt_op_id: id.into(),
                    slot,
                },
            )),
        )
    }

    async fn issue(&self, exchange: &Exchange) -> AttachmentMutation {
        let (_, id, proof) = exchange.0.authority();
        self.transport
            .attachment_mutation(&self.handle, &exchange.0, proof.unwrap(), id)
            .await
            .unwrap()
    }

    async fn reply(&self, stamp: AttachmentMutation, exchange: &Exchange) {
        self.transport
            .remember_attachment_receipts(
                &self.handle,
                exchange.0.authority().2.unwrap(),
                stamp,
                &exchange.1,
            )
            .await
            .unwrap();
    }

    async fn submit(&self, exchange: &Exchange) {
        self.reply(self.issue(exchange).await, exchange).await;
    }

    fn identity(&self, exchange: &Exchange) -> HostedAttachmentIdentity {
        let (authority, operation, proof) = exchange.0.authority();
        HostedAttachmentIdentity {
            runtime: self.handle.clone(),
            slot: self.agent.agent_id.clone(),
            authority_fence: authority,
            boot_id: proof.unwrap().runtime.boot_id.clone(),
            rt_op_id: operation.into(),
            conversation_id: self.agent.conversation_id.clone(),
            stream_id: None,
        }
    }

    async fn select(&self, exchange: &Exchange) -> crate::Result<Option<HostedAttachmentIdentity>> {
        let identity = self.identity(exchange);
        let authority = identity.authority_fence;
        let key = (self.handle.clone(), self.agent.agent_id.clone());
        with_hosted_attachment_identity(
            identity,
            self.transport.attachment_identity(
                &key,
                authority,
                self.agent.conversation_id.0.as_ref(),
            ),
        )
        .await
        .map(|(id, _)| id)
    }
}

async fn restore_then_restart(restore_fence: u64) {
    let (fixture, provider, runtime) = wire_fixture().await;
    let batch_id = "b".repeat(64);
    let batch = fixture.restore(restore_fence, restore_fence, &batch_id, false);
    let restart = fixture.restart(5, 5, &"d".repeat(64));
    fixture.submit(&batch).await;
    fixture.submit(&restart).await;
    assert_eq!(
        fixture
            .transport
            .cached_attachment_receipt(&fixture.handle, &fixture.agent.agent_id)
            .await
            .unwrap()
            .rt_op_id,
        batch_id,
        "an acknowledgement alone must preserve the selected Restore"
    );
    let (result, server) = attach(&fixture, &provider, &runtime, &restart, true).await;
    let channel = result.expect("receiver confirmed the Restart");
    assert!(
        matches!(fixture.select(&restart).await, Ok(Some(_))),
        "acknowledged Agent Restart must replace the Sandbox restore attachment"
    );
    let renewed = fixture.restore(restore_fence, 11, &batch_id, false);
    fixture.submit(&renewed).await;
    assert!(
        fixture.select(&batch).await.is_err(),
        "renewed Restore cannot resurrect its attachment"
    );
    let selected = fixture.select(&restart).await.unwrap().unwrap();
    assert_eq!(selected.rt_op_id, restart.0.authority().1);
    assert_eq!(selected.authority_fence, 5);
    assert_eq!(selected.stream_id, Some(uuid::Uuid::from_u128(1)));
    assert_eq!(
        fixture
            .transport
            .cached_attachment_receipt(&fixture.handle, &fixture.agent.agent_id)
            .await
            .unwrap()
            .rt_op_id,
        selected.rt_op_id
    );
    let next_batch = fixture.restore(restore_fence + 1, 12, &"e".repeat(64), false);
    fixture.submit(&next_batch).await;
    let (next, next_socket) = attach(&fixture, &provider, &runtime, &next_batch, true).await;
    let next = next.expect("the verified Sandbox successor replaces the Agent connection");
    assert!(fixture.select(&restart).await.is_err());
    fixture.transport.retire(&fixture.handle).await.unwrap();
    drop((channel, server, next, next_socket));
}

#[tokio::test]
async fn restore_seven_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(7).await;
}

#[tokio::test]
async fn restore_five_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(5).await;
}

#[tokio::test]
async fn late_restore_success_and_fault_preserve_the_newer_restart() {
    for fault in [false, true] {
        let fixture = Fixture::new();
        let batch = fixture.restore(7, 7, &"b".repeat(64), fault);
        let pending = fixture.issue(&batch).await;
        let restart = fixture.restart(5, 5, &"d".repeat(64));
        fixture.submit(&restart).await;
        fixture.reply(pending, &batch).await;
        fixture.submit(&batch).await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "delayed Sandbox outcome must preserve the later issued Agent Restart"
        );
        fixture
            .submit(&fixture.restore(6, 15, &"a".repeat(64), false))
            .await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "late Restore still bounds older Sandbox origins"
        );
    }
}

#[tokio::test]
async fn cross_domain_purge_preserves_restore_until_receiver_proves_a_successor() {
    let fixture = Fixture::new();
    let batch = fixture.restore(7, 7, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    let purge_id = "c".repeat(64);
    let purge = fixture.purge(5, 5, &purge_id);
    fixture.submit(&purge).await;
    assert!(
        fixture.select(&batch).await.is_ok(),
        "a historical Purge cannot invalidate another domain without receiver proof"
    );
    fixture.submit(&batch).await;
    assert!(
        fixture.select(&purge).await.is_err(),
        "a purge receipt cannot authorize an attachment"
    );
    let next = fixture.restart(6, 6, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture.submit(&fixture.purge(5, 19, &purge_id)).await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "renewed historical purge cannot remove its successor"
    );
}

#[tokio::test]
async fn unproved_batch_fault_preserves_the_agent_and_late_replay() {
    let fixture = Fixture::new();
    let restart = fixture.restart(9, 9, &"a".repeat(64));
    let pending = fixture.issue(&restart).await;
    fixture.submit(&restart).await;
    let fault = fixture.restore(5, 5, &"b".repeat(64), true);
    fixture.submit(&fault).await;
    assert!(
        fixture.select(&restart).await.is_ok(),
        "a per-slot fault lacks current cross-domain invalidation proof"
    );
    fixture.reply(pending, &restart).await;
    assert!(
        fixture.select(&fault).await.is_err(),
        "a fault cannot publish a restored conversation"
    );
    let successor = fixture.restart(10, 10, &"c".repeat(64));
    fixture.submit(&successor).await;
    fixture.submit(&fault).await;
    assert!(fixture.select(&successor).await.is_ok());
}

#[tokio::test]
async fn same_domain_origin_and_authority_survive_a_sandbox_handoff() {
    let fixture = Fixture::new();
    let restart = fixture.restart(7, 9, &"a".repeat(64));
    fixture.submit(&restart).await;
    let batch = fixture.restore(15, 15, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    fixture
        .submit(&fixture.restart(6, 20, &"c".repeat(64)))
        .await;
    fixture
        .submit(&fixture.restart(8, 8, &"d".repeat(64)))
        .await;
    assert!(
        fixture.select(&batch).await.is_ok(),
        "stale Agent origins and lower Agent authority stay fenced across Restore"
    );
    let next = fixture.restart(8, 10, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture
        .submit(&fixture.restart(7, 20, &"a".repeat(64)))
        .await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "valid Agent successor must survive stale same-domain replay"
    );
}

#[tokio::test]
async fn unproved_purge_preserves_the_restored_link_and_its_later_replacement() {
    let f = Fixture::new();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let register = async |domain, fence| {
        let epochs = f.transport.open_epochs(&key).await;
        let (updates, receive) = tokio::sync::mpsc::channel(4);
        let (opened, socket) =
            crate::hosted::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
        let authority = LinkAuthority {
            fence,
            receipt_domain: Some(domain),
        };
        let channel = f
            .transport
            .register_link_with_fence(key.clone(), epochs, opened, None, Some(authority), None)
            .await
            .unwrap();
        (channel, socket, receive)
    };
    f.submit(&f.restore(7, 7, &"b".repeat(64), false)).await;
    let original = register(AttachmentDomain::Sandbox, 7).await;
    let purge_id = "c".repeat(64);
    let purge = f.purge(5, 5, &purge_id);
    let pending = f.issue(&purge).await;
    f.submit(&purge).await;
    assert!(
        f.transport.state.lock().await.links.contains_key(&key),
        "without current receiver evidence Agent Purge must preserve the registered Restore link"
    );
    f.submit(&f.restart(6, 6, &"d".repeat(64))).await;
    let replacement = register(AttachmentDomain::Agent, 6).await;
    let id = f.transport.state.lock().await.links[&key].id;
    f.reply(pending, &purge).await;
    f.submit(&f.purge(5, 21, &purge_id)).await;
    assert_eq!(
        f.transport.state.lock().await.links[&key].id,
        id,
        "a delayed or renewed purge must preserve the replacement socket"
    );
    f.transport.retire(&key.0).await.unwrap();
    drop((original, replacement));
}

#[tokio::test]
async fn cross_domain_eviction_preserves_pending_operations_and_the_replay_horizon() {
    use super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    let f = Fixture::new();
    let restore = f.restore(7, 7, &"a".repeat(64), false);
    let mut pending = Vec::new();
    for n in 0..ATTACHMENT_OPERATION_HISTORY {
        pending.push(f.issue(&f.restart(9, 9, &format!("{n:064x}"))).await);
    }
    let reserve_restore = || {
        let (_, id, proof) = restore.0.authority();
        f.transport
            .attachment_mutation(&f.handle, &restore.0, proof.unwrap(), id)
    };
    assert!(
        reserve_restore().await.is_err(),
        "in-flight requests must keep their original stamps"
    );
    drop(pending);
    f.submit(&restore).await;
    let old = f.restart(9, 20, &format!("{:064x}", 0));
    let (_, id, proof) = old.0.authority();
    assert!(
        f.transport
            .attachment_mutation(&f.handle, &old.0, proof.unwrap(), id)
            .await
            .is_err(),
        "evicted Agent operation cannot return with a fresh sequence"
    );
    let next = f.restart(10, 10, &"c".repeat(64));
    f.submit(&next).await;
    f.submit(&restore).await;
    assert!(f.select(&next).await.is_ok());
}

#[tokio::test]
async fn previously_unseen_historical_restart_must_not_replace_current_restore() {
    let first = Fixture::new();
    let restart = first.restart(5, 5, &"d".repeat(64));
    first.submit(&restart).await;
    let (second, provider, runtime) = wire_fixture().await;
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    // This AM reconnects from durable identity before observing either mutation.
    let (live, socket) = attach(&second, &provider, &runtime, &batch, true).await;
    let live = live.unwrap();
    let key = (second.handle.clone(), second.agent.agent_id.clone());
    let original = second.transport.state.lock().await.links[&key].id;
    // The ledger returns the same inner receipt. This AM never issued the original Restart.
    second.submit(&restart).await;
    let (refused, _) = attach(&second, &provider, &runtime, &restart, false).await;
    assert!(
        refused.is_err(),
        "the receiver must reject the historical operation"
    );
    assert_eq!(second.transport.state.lock().await.links[&key].id, original);
    assert_eq!(
        second
            .transport
            .cached_attachment_receipt(&key.0, &key.1)
            .await
            .unwrap()
            .rt_op_id,
        batch.0.authority().1
    );
    drop((live, socket));
    assert!(
        second.select(&batch).await.is_ok(),
        "a first-seen retained acknowledgement must not displace the live Restore"
    );
}

#[tokio::test]
async fn unseen_historical_purge_must_leave_the_newer_restored_link_open() {
    let first = Fixture::new();
    let purge = first.purge(5, 5, &"c".repeat(64));
    first.submit(&purge).await;
    let second = Fixture::new();
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    second.submit(&batch).await;
    let key = (second.handle.clone(), second.agent.agent_id.clone());
    let epochs = second.transport.open_epochs(&key).await;
    let (updates, _receive) = tokio::sync::mpsc::channel(4);
    let (bridge, _socket) =
        crate::hosted::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
    let authority = LinkAuthority {
        fence: 7,
        receipt_domain: Some(AttachmentDomain::Sandbox),
    };
    let _channel = second
        .transport
        .register_link_with_fence(key.clone(), epochs, bridge, None, Some(authority), None)
        .await
        .unwrap();
    let original = second.transport.state.lock().await.links[&key].id;
    second.submit(&purge).await;
    assert_eq!(
        second
            .transport
            .state
            .lock()
            .await
            .links
            .get(&key)
            .map(|link| link.id),
        Some(original),
        "first-seen historical Purge must leave the later Restore socket registered"
    );
}

use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;

async fn wire_fixture() -> (Fixture, TcpListener, TcpListener) {
    let mut fixture = Fixture::new();
    let provider = listener().await;
    let runtime = listener().await;
    fixture.transport =
        ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
            format!("http://{}", provider.local_addr().unwrap()),
            "fixture",
        ))
        .unwrap();
    fixture
        .transport
        .bind_runtime(&fixture.handle, "logical-sandbox")
        .await
        .unwrap();
    (fixture, provider, runtime)
}

async fn attach(
    fixture: &Fixture,
    provider: &TcpListener,
    runtime: &TcpListener,
    exchange: &Exchange,
    live: bool,
) -> (
    crate::Result<ConversationChannel>,
    Option<WebSocketStream<TcpStream>>,
) {
    attach_during(
        fixture,
        provider,
        runtime,
        exchange,
        live,
        std::future::ready(()),
    )
    .await
}

async fn attach_during(
    fixture: &Fixture,
    provider: &TcpListener,
    runtime: &TcpListener,
    exchange: &Exchange,
    live: bool,
    before_ready: impl std::future::Future<Output = ()>,
) -> (
    crate::Result<ConversationChannel>,
    Option<WebSocketStream<TcpStream>>,
) {
    let identity = fixture.identity(exchange);
    let server = async {
        let (mut discovery, _) = provider.accept().await.unwrap();
        let _request = read_request(&mut discovery).await;
        discovery
            .write_all(&json_response(&serde_json::json!({
                "endpoint": format!("{}/proxy/3001", runtime.local_addr().unwrap())
            })))
            .await
            .unwrap();
        discovery.shutdown().await.unwrap();
        let (mut stream, _) = runtime.accept().await.unwrap();
        if !live {
            let request = request_text(read_request(&mut stream).await);
            assert!(request.contains(&format!("rtOpId={}", identity.rt_op_id)));
            stream
                .write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            return None;
        }
        #[allow(clippy::result_large_err)]
        let mut socket =
            tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
                let url = reqwest::Url::parse(&format!("http://fixture{}", request.uri())).unwrap();
                let query: BTreeMap<_, _> = url.query_pairs().collect();
                assert_eq!(query["rtOpId"], identity.rt_op_id.as_str());
                assert_eq!(query["bootId"], identity.boot_id.as_str());
                assert_eq!(query["conversationId"], identity.conversation_id.0.as_ref());
                assert_eq!(query["outputAck"], "1");
                assert_eq!(request.headers()["OPEN-SANDBOX-API-KEY"], "fixture");
                Ok(response)
            })
            .await
            .unwrap();
        before_ready.await;
        let stream = uuid::Uuid::from_u128(1);
        let ready = serde_json::json!({
            "t":"ready", "wireVersion":1, "lanes":["ctl","conv"], "agentId":identity.slot.as_str(),
            "outputAcknowledgement":{"version":1,"streamId":stream},
            "reattachedOutput":super::super::open::fixture_ready_boundary(stream)
        });
        socket.send(Message::Text(ready.to_string())).await.unwrap();
        for (cursor, method) in [(1, "initialize"), (2, "session/load")] {
            let request = receive_websocket_json(&mut socket).await;
            assert_eq!(request["method"], method);
            super::open_tests::reply_at(&mut socket, cursor, &request, serde_json::json!({})).await;
        }
        Some(socket)
    };
    let (updates, _receive) = tokio::sync::mpsc::channel(16);
    let client = with_hosted_attachment_identity(
        identity.clone(),
        fixture.transport.attach_agent(
            &fixture.handle,
            &identity.slot,
            identity.authority_fence,
            identity.conversation_id.0.as_ref(),
            &fixture.agent.cwd,
            super::super::open::attachment_settings(),
            updates,
        ),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(client, server)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn restart_purges_its_own_opening_but_foreign_fault_cannot_cancel_ready() {
    for purge_same_agent in [false, true] {
        let (f, provider, runtime) = wire_fixture().await;
        let batch = f.restore(7, 7, &"b".repeat(64), false);
        let restart = f.restart(5, 5, &"d".repeat(64));
        f.submit(&batch).await;
        f.submit(&restart).await;
        let interruption = if purge_same_agent {
            f.purge(6, 6, &"e".repeat(64))
        } else {
            f.restore(8, 8, &"a".repeat(64), true)
        };
        let (result, socket) = attach_during(
            &f,
            &provider,
            &runtime,
            &restart,
            true,
            f.submit(&interruption),
        )
        .await;
        let key = (f.handle.clone(), f.agent.agent_id.clone());
        let registered = f.transport.state.lock().await.links.contains_key(&key);
        if purge_same_agent {
            assert!(
                result.is_err(),
                "a same-domain purge must withdraw an opening Restart"
            );
            assert!(!registered);
        } else {
            // The receiver still proves this Restart. No local link was present when the historical fault arrived.
            assert!(
                result.is_ok(),
                "the current Agent receiver must determine its attachment"
            );
            assert!(registered);
        }
        f.transport.retire(&f.handle).await.unwrap();
        drop((result, socket));
    }
}

#[tokio::test]
async fn current_agent_purge_closes_the_confirmed_socket_and_rejects_replay() {
    let (f, provider, runtime) = wire_fixture().await;
    let batch = f.restore(7, 7, &"a".repeat(64), false);
    let restart = f.restart(5, 5, &"b".repeat(64));
    f.submit(&batch).await;
    f.submit(&restart).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &restart, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    assert!(f.transport.state.lock().await.links.contains_key(&key));
    f.submit(&f.purge(6, 6, &"e".repeat(64))).await;
    assert!(!f.transport.state.lock().await.links.contains_key(&key));
    f.submit(&restart).await;
    assert!(
        f.select(&restart).await.is_err(),
        "the Agent purge tombstone must fence the old Restart"
    );
    drop((channel, socket));
}

#[tokio::test]
async fn refused_same_domain_candidate_preserves_the_verified_receipt_and_link() {
    let (f, provider, runtime) = wire_fixture().await;
    let original = f.restart(5, 5, &"a".repeat(64));
    f.submit(&original).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &original, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let link = f.transport.state.lock().await.links[&key].id;
    let successor = f.restart(6, 6, &"b".repeat(64));
    f.submit(&successor).await;
    let (refused, _) = attach(&f, &provider, &runtime, &successor, false).await;
    assert!(refused.is_err());
    assert_eq!(
        f.transport
            .cached_attachment_receipt(&key.0, &key.1)
            .await
            .unwrap()
            .rt_op_id,
        original.0.authority().1,
        "a refused successor must preserve the proved same-domain receipt"
    );
    assert_eq!(f.transport.state.lock().await.links[&key].id, link);
    f.transport.retire(&f.handle).await.unwrap();
    drop((channel, socket));
}

#[tokio::test]
async fn stop_requires_the_agent_fence_domain_to_close_a_proved_link() {
    for known_agent in [false, true] {
        let (f, provider, runtime) = wire_fixture().await;
        let current = if known_agent {
            let restart = f.restart(5, 5, &"a".repeat(64));
            f.submit(&restart).await;
            restart
        } else {
            // A manager can reattach from durable Restore identity alone.
            f.restore(5, 5, &"b".repeat(64), false)
        };
        let (channel, socket) = attach(&f, &provider, &runtime, &current, true).await;
        let channel = channel.unwrap();
        let key = (f.handle.clone(), f.agent.agent_id.clone());
        let id = f.transport.state.lock().await.links[&key].id;
        if let Some(stamp) = f.transport.mutation_close_stamp(&key, 7).await {
            f.transport.close_link_at(key.clone(), stamp).await;
        }
        assert_eq!(
            f.transport
                .state
                .lock()
                .await
                .links
                .get(&key)
                .map(|link| link.id),
            (!known_agent).then_some(id),
            "an Agent Stop must preserve a link whose fence domain is unknown"
        );
        f.transport.retire(&f.handle).await.unwrap();
        drop((channel, socket));
    }
}

#[tokio::test]
async fn a_restart_issued_before_restore_can_finish_after_its_confirmed_attachment() {
    let (f, provider, runtime) = wire_fixture().await;
    let restart = f.restart(5, 5, &"a".repeat(64));
    let outstanding = f.issue(&restart).await;
    let restore = f.restore(7, 7, &"b".repeat(64), false);
    f.submit(&restore).await;
    let (original, original_socket) = attach(&f, &provider, &runtime, &restore, true).await;
    let original = original.unwrap();
    f.reply(outstanding, &restart).await;
    assert!(
        f.select(&restart).await.is_ok(),
        "local issue order must let the receiver verify the late Restart"
    );
    let (result, socket) = attach(&f, &provider, &runtime, &restart, true).await;
    let successor = result.expect("receiver confirmed the late Restart");
    assert!(f.select(&restore).await.is_err());
    f.transport.retire(&f.handle).await.unwrap();
    drop((original, original_socket, successor, socket));
}
