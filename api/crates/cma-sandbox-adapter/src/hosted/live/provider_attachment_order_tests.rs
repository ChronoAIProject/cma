//! Exercise the provider's original reservations, typed replies and fenced lookup on one boot.
use super::super::discovery::AttachmentMutation;
use super::*;
use crate::hosted::live::{with_hosted_attachment_identity, HostedAttachmentIdentity};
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
        fixture.identity(exchange),
        live,
        std::future::ready(()),
    )
    .await
}

async fn attach_during(
    fixture: &Fixture,
    provider: &TcpListener,
    runtime: &TcpListener,
    identity: HostedAttachmentIdentity,
    live: bool,
    before_ready: impl std::future::Future<Output = ()>,
) -> (
    crate::Result<ConversationChannel>,
    Option<WebSocketStream<TcpStream>>,
) {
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
                if let Some(stream) = identity.stream_id {
                    assert_eq!(query["streamId"], stream.to_string());
                }
                assert_eq!(request.headers()["OPEN-SANDBOX-API-KEY"], "fixture");
                Ok(response)
            })
            .await
            .unwrap();
        before_ready.await;
        let stream = identity.stream_id.unwrap_or(uuid::Uuid::from_u128(1));
        let ready = serde_json::json!({
            "t":"ready", "wireVersion":1, "lanes":["ctl","conv"], "agentId":identity.slot.as_str(),
            "outputAcknowledgement":{"version":1,"streamId":stream},
            "reattachedOutput":super::super::open::fixture_ready_boundary(stream)
        });
        socket.send(Message::Text(ready.to_string())).await.unwrap();
        for (cursor, method) in [(1, "initialize"), (2, "session/load")] {
            let request = receive_websocket_json(&mut socket).await;
            assert_eq!(request["method"], method);
            super::open_tests::reply_at(
                &mut socket,
                stream,
                cursor,
                &request,
                serde_json::json!({}),
            )
            .await;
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

#[path = "provider_attachment_order_tests/handoff.rs"]
mod handoff;
#[path = "provider_attachment_order_tests/ordering.rs"]
mod ordering;
#[path = "provider_attachment_order_tests/registration.rs"]
mod registration;
