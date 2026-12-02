use super::*;
use crate::store::MongoSandboxStore;
use axum::{
    extract::ConnectInfo,
    http::Version,
    middleware::{from_fn, Next},
    response::Response,
};
use cmaeg::providers::{
    ProviderClient, ProviderError, ProviderRegistry, ResponsesEvent, TurnRequest, TurnStream,
};
use cmaeg_core::{
    channel::Secret,
    ids::{ConversationId, IdempotencyKey, ProviderSlug},
};
use layer3_adapter::{ConversationUpdate, PromptIdentity, PromptResponse, TurnStopReason};
use mongodb::{
    bson::{doc, Document},
    Client, Database,
};
use std::{
    net::SocketAddr,
    time::{Duration, SystemTime},
};
use tokio::{sync::Semaphore, time::timeout};

#[path = "eg_goaway_wire.rs"]
mod wire;

const ORIGINAL: &str = "agt_goaway_original";
const FRESH: &str = "agt_goaway_fresh";
const DEADLINE: Duration = Duration::from_secs(30);

#[derive(Debug)]
struct Post {
    replica: &'static str,
    peer: SocketAddr,
    key: String,
    body: axum::body::Bytes,
    command: String,
    response: String,
}

struct HoldReply {
    admitted: Semaphore,
}

fn router(
    store: Arc<MongoSandboxStore>,
    replica: &'static str,
    posts: Arc<Mutex<Vec<Post>>>,
    hold: Option<Arc<HoldReply>>,
) -> Router {
    let authority = Arc::new(Authority);
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let reads = AgentReadService::new(store.clone(), Arc::new(UnavailableSandboxResources))
        .with_resource_access(access.clone())
        .with_response_logs(store.response_log_reader());
    let commands = AgentCommandService::new(store, access, authority);
    layer1_public::responses::v2::router(layer1_public::responses::v2::ResponsesV2State::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        commands,
        reads,
    ))
    .layer(from_fn(move |request: Request<Body>, next: Next| {
        let posts = posts.clone();
        let hold = hold.clone();
        async move {
            assert_eq!(request.version(), Version::HTTP_2);
            assert_eq!(request.method(), Method::POST);
            let ConnectInfo(peer) = *request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .unwrap();
            let key = request.headers()["idempotency-key"]
                .to_str()
                .unwrap()
                .to_owned();
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, 16 * 1024).await.unwrap();
            let mut request = Request::from_parts(parts, Body::from(body.clone()));
            fixture_support::attach_identity(&mut request, "owner");
            let response: Response = next.run(request).await;
            assert_eq!(response.status(), StatusCode::OK);
            posts.lock().unwrap().push(Post {
                replica,
                peer,
                key,
                body,
                command: response.headers()["x-cma-command-id"]
                    .to_str()
                    .unwrap()
                    .to_owned(),
                response: response.headers()["x-cma-response-id"]
                    .to_str()
                    .unwrap()
                    .to_owned(),
            });
            if let Some(hold) = hold {
                // CMA has returned its acceptance headers, while the socket has
                // sent none of them. Keep it there until the relay disconnects.
                hold.admitted.add_permits(1);
                std::future::pending::<()>().await;
            }
            response
        }
    }))
}

async fn seed(store: &MongoSandboxStore) {
    let sandbox = test_resources::sandbox("sbx_goaway", "owner");
    let workspace = test_resources::workspace("wks_goaway", sandbox.id.as_str(), "owner");
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    for (id, worktree_id) in [(ORIGINAL, "wt_goaway_original"), (FRESH, "wt_goaway_fresh")] {
        let mut agent = test_resources::agent(
            id,
            worktree_id,
            workspace.id.as_str(),
            sandbox.id.as_str(),
            "owner",
            AgentStatus::Ready,
        );
        agent.conversation.conversation_id = Some(format!("{id}-conversation"));
        agent.conversation.runtime_generation = Some(1);
        agent.ready_at = Some(agent.created_at.clone());
        agent.conversation.last_seq = 0;
        store
            .create_worktree(test_resources::worktree(
                worktree_id,
                workspace.id.as_str(),
                sandbox.id.as_str(),
                id,
                "owner",
            ))
            .await
            .unwrap();
        store.create_agent(agent.clone()).await.unwrap();
        for kind in [
            AgentLogKind::Created {
                workspace_id: workspace.id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 1,
            },
        ] {
            store
                .append_agent_log(&agent.id, AT.into(), kind)
                .await
                .unwrap();
        }
    }
}

fn make_client(address: SocketAddr) -> (ProviderClient, ProviderSlug) {
    let registry = ProviderRegistry::parse(
        &json!([{
            "slug": "cma", "base_url": format!("http://provider.svc:{}", address.port()),
            "kind": "responses_http", "max_inflight": 4,
            "paths": {"agent_card": "/agent-card", "binding": "/bindings/{binding_id}",
                "conversation": "/bindings/{binding_id}/conversations/{conversation_id}",
                "responses": "/api/v2/responses"}
        }])
        .to_string(),
    )
    .unwrap();
    let provider = ProviderSlug::new("cma").unwrap();
    let connect_timeout = Duration::from_secs(3);
    let client = ProviderClient::new(registry, connect_timeout, DEADLINE, 4)
        .unwrap()
        .with_test_response_address(&provider, address);
    (client, provider)
}

fn request_for(agent: &str, key: &str) -> TurnRequest {
    TurnRequest {
        nyxid_trace: false,
        timing: None,
        conversation_id: ConversationId::new(agent).unwrap(),
        input: vec![json!({"role": "user", "content": "Check local HTTP/2 retirement."})],
        idempotency_key: IdempotencyKey::new(key).unwrap(),
        metadata: Default::default(),
        agent_key: Secret::new("fixture-key"),
        event_context: None,
    }
}

async fn complete(store: Arc<MongoSandboxStore>, id: &str, calls: Arc<AtomicUsize>) {
    struct Runtime(Arc<AtomicUsize>);
    #[async_trait]
    impl AgentRuntimeRegistry for Runtime {
        async fn resolve(
            &self,
            _: &AgentRuntimeTarget,
        ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
            let calls = self.0.clone();
            Ok(AgentRuntimeConnection {
                capabilities: layer2_core::RuntimeCapabilities::new([
                    layer2_core::RuntimeCapability::Conversation,
                ]),
                input: AgentRuntimeInputSender::spawn(4, move |_| {
                    calls.fetch_add(1, SeqCst);
                    async { Ok(()) }
                }),
            })
        }
        async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
            Ok(())
        }
    }
    let id = AgentId(id.into());
    let now = SystemTime::now();
    let claim = store
        .claim_next_command(CommandClaimRequest {
            agent_id: id.clone(),
            holder: "goaway-worker".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + DEADLINE),
        })
        .await
        .unwrap()
        .unwrap();
    let caller = Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    AgentOperationService::new(store.clone(), Arc::new(Runtime(calls)))
        .execute_claimed_command(&caller, &claim)
        .await
        .unwrap();
    store
        .release_command_claim(
            &claim.work.lease.as_ref().unwrap().claim,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let agent = store.get_agent(&id).await.unwrap().unwrap();
    let generation = agent.conversation.runtime_generation.unwrap();
    let turn = agent.conversation.active_turn.unwrap();
    let outcome = DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &id,
            generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEndedForPrompt {
                prompt_id: PromptIdentity::new(
                    agent.conversation.conversation_id.as_deref().unwrap(),
                    generation,
                    turn,
                ),
                response: PromptResponse::new(TurnStopReason::EndTurn),
            },
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert!(outcome.turn_closed);
    assert_eq!(
        store
            .reconcile_command(&claim.receipt.envelope.command_id)
            .await
            .unwrap()
            .status,
        AgentResponseStatus::Completed,
    );
}

async fn accepted(stream: &mut TurnStream) -> String {
    (&mut stream.accepted).await.unwrap().response_id
}

async fn terminal(mut stream: TurnStream, expected: &str) {
    let mut completed = 0;
    while let Some(event) = stream.events.recv().await {
        match event {
            ResponsesEvent::Completed {
                response,
                matching_response_identity,
            } => {
                assert!(matching_response_identity);
                assert_eq!(response["id"], expected);
                completed += 1;
            }
            ResponsesEvent::Created { .. } | ResponsesEvent::InProgress { .. } => {}
            other => panic!("unexpected response event: {other:?}"),
        }
    }
    assert_eq!(completed, 1);
}

async fn check(db: Database, lose_reply: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let first = Arc::new(
        MongoSandboxStore::open(db.client(), db.name())
            .await
            .unwrap(),
    );
    seed(&first).await;
    let second_client = Client::with_uri_str(uri).await.unwrap();
    let second = Arc::new(
        MongoSandboxStore::open(&second_client, db.name())
            .await
            .unwrap(),
    );
    let posts = Arc::new(Mutex::new(Vec::<Post>::new()));
    let hold = lose_reply.then(|| {
        Arc::new(HoldReply {
            admitted: Semaphore::new(0),
        })
    });
    let a = wire::Server::start(router(first, "A", posts.clone(), hold.clone()), wire::AGE).await;
    let b = wire::Server::start(router(second.clone(), "B", posts.clone(), None), DEADLINE).await;
    let mut route = wire::Route::start(a.address, b.address).await;
    let (client, provider) = make_client(route.address);
    let original = request_for(ORIGINAL, "goaway-original");
    let ledger = db.collection::<Document>("agent_commands");
    let mut old_stream = None;
    let id = if let Some(hold) = hold {
        let sending = client.start_turn(&provider, original.clone());
        tokio::pin!(sending);
        tokio::select! {
            result = &mut sending => panic!("unexpected original reply: {result:?}"),
            permit = hold.admitted.acquire() => permit.unwrap().forget(),
        }
        assert_eq!(ledger.count_documents(doc! {}).await.unwrap(), 1);
        assert_eq!((&mut route.goaway).await.unwrap(), 1);
        route.drop_old.send(()).unwrap();
        assert!(matches!(sending.await, Err(ProviderError::Unavailable(_))));
        (&mut route.old_closed).await.unwrap();
        let id = posts.lock().unwrap()[0].response.clone();
        println!("HTTP/2 final GOAWAY last_stream=1 on AM A; one committed POST; original client returned transport unavailable before acceptance");
        id
    } else {
        let mut old = client
            .start_turn(&provider, original.clone())
            .await
            .unwrap();
        let id = accepted(&mut old).await;
        assert_eq!((&mut route.goaway).await.unwrap(), 1);
        assert!(matches!(
            route.old_closed.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        old_stream = Some(old);
        println!("HTTP/2 final GOAWAY last_stream=1 on AM A; original acceptance received; old connection open");
        id
    };
    assert_eq!(ledger.count_documents(doc! {}).await.unwrap(), 1);
    let mut fresh = client
        .start_turn(&provider, request_for(FRESH, "goaway-fresh"))
        .await
        .unwrap();
    let fresh_id = accepted(&mut fresh).await;
    assert_ne!(fresh_id, id);
    let mut replay = client.start_turn(&provider, original).await.unwrap();
    assert_eq!(accepted(&mut replay).await, id);
    {
        let posts = posts.lock().unwrap();
        assert_eq!(posts.len(), 3);
        let [original, fresh, replay] = posts.as_slice() else {
            unreachable!()
        };
        assert_eq!(
            [original.replica, fresh.replica, replay.replica],
            ["A", "B", "B"]
        );
        assert_ne!(original.peer, fresh.peer);
        assert_eq!(fresh.peer, replay.peer);
        assert_eq!(original.key, replay.key);
        assert_eq!(original.body, replay.body);
        assert_eq!(original.command, replay.command);
        assert_eq!(original.response, replay.response);
        assert_ne!(original.command, fresh.command);
    }
    assert_eq!(ledger.count_documents(doc! {}).await.unwrap(), 2);
    let calls = Arc::new(AtomicUsize::new(0));
    complete(second.clone(), ORIGINAL, calls.clone()).await;
    complete(second, FRESH, calls.clone()).await;
    assert_eq!(calls.load(SeqCst), 2);
    terminal(fresh, &fresh_id).await;
    terminal(replay, &id).await;
    if let Some(old) = old_stream {
        terminal(old, &id).await;
        (&mut route.old_closed).await.unwrap();
        println!("original AM A stream completed after AM B accepted the new stream and replay");
    }
    assert_eq!(ledger.count_documents(doc! {}).await.unwrap(), 2);
    println!("HTTP/2 POSTs A=1 B=2; B reused one new TCP connection; replay key/body/command/response matched; Mongo records=2; dispatches=2; B streams completed");
    drop(client);
    route.task.await.unwrap();
    a.stop().await;
    b.stop().await;
}

async fn run(lose_reply: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("eg_goaway_{}", uuid::Uuid::new_v4().simple()));
    let result = tokio::spawn(timeout(DEADLINE, check(db.clone(), lose_reply))).await;
    db.drop().await.unwrap();
    result
        .unwrap()
        .expect("GOAWAY scenario completed before deadline");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn eg_reconnects_to_second_am_and_drains_the_original_stream() {
    run(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn eg_retries_unacknowledged_post_on_second_am_without_duplicate_admission() {
    run(true).await;
}
