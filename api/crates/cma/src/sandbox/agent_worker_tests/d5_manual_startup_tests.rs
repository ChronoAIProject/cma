use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use cma_conversation_service::AgentOperationService;
use cma_core_store::agent_command_store::AgentCommandStore;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    agent_ownership::AgentPlacementTarget,
    profiles::AgentProfileRef,
    resource_access::ResourceAccessService,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentResponseStatus, AgentSourceKind, CommandFailureCode,
        },
        store::AgentControlStore as _,
        Agent, AgentContextService, AgentOrigin, AgentStatus, CreateAgent,
    },
    Authorization, Caller, Capability, SubjectId, WorktreeId,
};
use layer3_adapter::{
    AdapterError, AgentSlot, ContentBlock, ConversationUpdate, PromptResponse, TurnStopReason,
};
use mongodb::{
    bson::{doc, Document},
    Client,
};

use super::{
    super::{
        agent_profile,
        ledger_hold_tests::{scoped_receiver, ReceiverEffect},
        sdk_conformance_tests, Harness,
    },
    scoped_startup::Fixture,
};
use crate::auth::{
    persistence::{DurableSubjectTokens, MemoryAuthStore, SecretValue, SubjectAuthState},
    AuthMode, AuthState, ProviderMetadata,
};
use crate::{commands::ResourceCommandExecution, store::MongoSandboxStore};

const FIRST_MESSAGE: &str = "Summarize the project layout.";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn manual_create_first_message_completes_under_its_startup_authority() {
    exercise_startup(AuthorityCase::Original).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn manual_create_first_message_refuses_revoked_or_foreign_authority() {
    for case in [
        AuthorityCase::Revoked,
        AuthorityCase::Foreign,
        AuthorityCase::Forged,
        AuthorityCase::Stale,
        AuthorityCase::ReplayedAgent,
    ] {
        exercise_startup(case).await;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthorityCase {
    Original,
    Revoked,
    Foreign,
    Forged,
    Stale,
    ReplayedAgent,
}

async fn exercise_startup(case: AuthorityCase) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let mut fixture = Fixture::new(Client::with_uri_str(uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let owner = &harness.workspace.owner;
    let authorization = Authorization::new([Capability::UseOwnSandboxes]);
    let caller = Caller::new(owner.clone(), authorization.clone());
    let (auth, revoked, provider) = provider_authority(owner, authorization).await;
    let (services, context) = sdk_conformance_tests::startup_projection_components(harness).await;
    let request = create_request();
    let agent = services
        .agents()
        .create(&caller, &harness.workspace.id, request.clone())
        .await
        .unwrap();
    assert_eq!(agent.creation_key, format!("manual:{}", agent.id));
    let startup = fixture.admitted_lease(&agent.id).await;
    fixture.run_startup(&agent.id).await;
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let command = fixture.command(&agent).await.unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        i64::try_from(startup.op_fence).unwrap()
    );
    let command_id = layer2_core::ids::AgentCommandId(command.get_str("_id").unwrap().into());
    let original = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    let envelope = &original.receipt.envelope;
    assert_eq!(envelope.source.kind, AgentSourceKind::Api);
    assert_eq!(envelope.source.reference, startup.op_id);
    assert_eq!(envelope.correlation_id, startup.op_id);
    let original_authority = format!("agent-startup:{}", startup.op_id);
    assert_eq!(envelope.authorization.authority_id, original_authority);

    match case {
        AuthorityCase::Original => {}
        AuthorityCase::Revoked => revoked.store(true, Ordering::SeqCst),
        AuthorityCase::Foreign | AuthorityCase::ReplayedAgent => {
            let other = services
                .agents()
                .create(&caller, &harness.workspace.id, request)
                .await
                .unwrap();
            let foreign = fixture.admitted_lease(&other.id).await;
            assert_ne!(foreign.op_id, startup.op_id);
            let mut changes = doc! {
                "record.receipt.envelope.authorization.authority_id":
                    format!("agent-startup:{}", foreign.op_id),
            };
            if case == AuthorityCase::ReplayedAgent {
                changes.extend(doc! {
                    "record.receipt.envelope.correlation_id": &foreign.op_id,
                    "record.receipt.envelope.source.reference": &foreign.op_id,
                });
            }
            change_command(&fixture, &original, changes).await;
        }
        AuthorityCase::Forged => {
            change_command(
                &fixture,
                &original,
                doc! {
                    "record.receipt.envelope.authorization.authority_id": "agent-startup:forged",
                },
            )
            .await;
        }
        AuthorityCase::Stale => {
            change_command(
                &fixture,
                &original,
                doc! {
                    "startup_release_fence": command.get_i64("startup_release_fence").unwrap() + 1,
                },
            )
            .await;
        }
    }
    let ownership = fixture.authority(&agent).await;
    let worker = command_worker(harness, context, auth);
    ownership
        .run(worker.run_scheduled(&command_id))
        .await
        .unwrap()
        .unwrap();
    let dispatched = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    if case == AuthorityCase::Original {
        assert_completed_prompt(harness, &ready, &original, dispatched).await;
    } else {
        assert!(harness.backend.prompt_acceptances().is_empty(), "{case:?}");
        assert!(dispatched.work.dispatch.is_none(), "{case:?}");
        assert_eq!(dispatched.status, AgentResponseStatus::Failed, "{case:?}");
        assert_eq!(
            dispatched.work.failure.unwrap().code,
            CommandFailureCode::AuthorityRevoked,
            "{case:?}"
        );
    }
    provider.abort();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn recovered_worktree_releases_the_original_manual_first_message() {
    let (fixture, receiver) = scoped_receiver().await;
    let harness = &fixture.harness;
    let owner = &harness.workspace.owner;
    let permissions = Authorization::new([Capability::UseOwnSandboxes]);
    let caller = Caller::new(owner.clone(), permissions.clone());
    let (auth, _, provider) = provider_authority(owner, permissions).await;
    let (services, context) = sdk_conformance_tests::startup_projection_components(harness).await;
    let agent = services
        .agents()
        .create(&caller, &harness.workspace.id, create_request())
        .await
        .unwrap();
    let startup = fixture.lease(&agent.id).await;
    let commands = fixture.database.collection::<Document>("agent_commands");
    let filter = doc! {"agent_id":agent.id.as_str()};
    let pending = commands.find_one(filter.clone()).await.unwrap().unwrap();
    let command_id = layer2_core::ids::AgentCommandId(pending.get_str("_id").unwrap().into());
    let original = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.get_str("status").unwrap(), "pending_startup");
    assert_eq!(original.receipt.envelope.source.reference, startup.op_id);

    receiver.refuse(
        ReceiverEffect::Open,
        AdapterError::Rejected(
            "agent_worktree_checkout_retained: fixture left a partial checkout".into(),
        ),
    );
    fixture.run(&fixture.candidate(&agent.id).await).await;
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Failed);
    let replacement = harness
        .store
        .begin_agent_worktree_recovery(
            &agent.id,
            &caller,
            "awr_manual_first_message",
            &WorktreeId::generate(),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert_ne!(replacement.worktree_id, agent.worktree_id);
    let successor = fixture.lease(&agent.id).await;
    assert!(replacement.is_worktree_recovery_startup(&successor));
    assert_ne!(successor.op_id, startup.op_id);
    fixture.run(&fixture.candidate(&agent.id).await).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    let released = commands.find_one(filter).await.unwrap().unwrap();
    assert_eq!(released.get("_id"), pending.get("_id"));
    assert_eq!(
        released.get("startup_operation"),
        pending.get("startup_operation")
    );
    assert_eq!(released.get_str("status").unwrap(), "queued");
    assert_eq!(
        released.get_i64("startup_release_fence").unwrap(),
        i64::try_from(ready.operation_fence()).unwrap()
    );
    assert!(ready.operation_fence() >= successor.op_fence);
    let ownership = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id,
            sandbox_id: agent.sandbox_id,
        })
        .await
        .unwrap()
        .unwrap();
    let worker = command_worker(harness, context, auth);
    ownership
        .run(worker.run_scheduled(&command_id))
        .await
        .unwrap()
        .unwrap();
    let dispatched = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_completed_prompt(harness, &ready, &original, dispatched).await;
    provider.abort();
    fixture.database.drop().await.unwrap();
}

fn create_request() -> CreateAgent {
    let profile = agent_profile(Vec::new());
    CreateAgent {
        profile: AgentProfileRef::new(profile.id, profile.revision),
        title: None,
        first_message: Some(FIRST_MESSAGE.into()),
        origin: AgentOrigin::Manual,
    }
}

fn command_worker(
    harness: &Harness<MongoSandboxStore>,
    context: Arc<AgentContextService>,
    auth: Arc<AuthState>,
) -> Arc<AgentCommandWorker> {
    AgentCommandWorker::new(
        harness.store.clone(),
        Arc::new(ResourceCommandExecution {
            source_guard: None,
            authority: auth.clone(),
            access: Arc::new(ResourceAccessService::new(harness.store.clone(), auth)),
            store: harness.store.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
            context,
        }),
        "d5-manual-command-worker".into(),
    )
    .unwrap()
}

async fn assert_completed_prompt(
    harness: &Harness<MongoSandboxStore>,
    ready: &Agent,
    original: &AdmittedAgentCommand,
    dispatched: AdmittedAgentCommand,
) {
    let command_id = &original.receipt.envelope.command_id;
    let inputs = harness.backend.prompt_acceptances();
    let [prompt] = inputs.as_slice() else {
        panic!(
            "expected one startup prompt, got {} for {:?}",
            inputs.len(),
            dispatched.work.failure
        );
    };
    let slot = AgentSlot::new(ready.id.as_str());
    assert_eq!(prompt.slot, slot);
    assert_eq!(
        Some(prompt.conversation_id.0.as_ref()),
        ready.conversation.conversation_id.as_deref()
    );
    assert!(matches!(
        prompt.content.as_slice(),
        [ContentBlock::Text(text)] if text.text == FIRST_MESSAGE
    ));
    assert_eq!(dispatched.receipt, original.receipt);
    let dispatch = dispatched.work.dispatch.unwrap();
    assert_eq!(
        dispatch.runtime_generation,
        ready.conversation.runtime_generation.unwrap()
    );
    harness
        .backend
        .send_agent_update(
            &harness.runtime,
            &slot,
            ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let settled = harness.store.reconcile_command(command_id).await.unwrap();
            if settled.status.is_terminal() {
                assert_eq!(settled.status, AgentResponseStatus::Completed);
                assert_eq!(settled.receipt, original.receipt);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the startup turn should settle its original command");
    let settled = harness.stored(&ready.id).await;
    assert_eq!(settled.status, AgentStatus::Ready);
    assert!(settled.conversation.active_turn.is_none());
    assert_eq!(
        settled.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(harness.backend.prompt_acceptances().len(), 1);
}

async fn change_command(fixture: &Fixture, original: &AdmittedAgentCommand, mut changes: Document) {
    let id = &original.receipt.envelope.command_id;
    if let Ok(authority_id) = changes.get_str("record.receipt.envelope.authorization.authority_id")
    {
        let mut forged = original.clone();
        forged.receipt.envelope.authorization.authority_id = authority_id.into();
        changes.insert("scope", forged.scope());
    }
    let changed = fixture
        .database
        .collection::<Document>("agent_commands")
        .update_one(doc! {"_id":id.as_str()}, doc! {"$set":changes})
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
}

struct Standing {
    owner: SubjectId,
    revoked: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(subject == &self.owner && self.revoked.load(Ordering::SeqCst))
    }
}

async fn provider_authority(
    owner: &SubjectId,
    authorization: Authorization,
) -> (Arc<AuthState>, Arc<AtomicBool>, tokio::task::JoinHandle<()>) {
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    use serde_json::json;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let identity = json!({"active":true, "sub":owner.as_str(), "permissions":["cma:sandbox:use"]});
    let userinfo = identity.clone();
    let routes = Router::new()
        .route("/userinfo", get(move || async move { Json(userinfo) }))
        .route("/introspect", post(move || async move { Json(identity) }));
    let provider = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let store = Arc::new(MemoryAuthStore::default());
    store
        .put_subject(SubjectAuthState::new(
            owner.clone(),
            authorization,
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("local-d5-fixture".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        ))
        .await
        .unwrap();
    let mut auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: base.clone(),
            client_id: "test-client".into(),
            client_secret: "test-fixture".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
        store,
    );
    *auth.fixture_metadata().write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/token"),
        userinfo_endpoint: Some(format!("{base}/userinfo")),
        introspection_endpoint: Some(format!("{base}/introspect")),
    });
    let revoked = Arc::new(AtomicBool::new(false));
    Arc::get_mut(&mut auth)
        .unwrap()
        .set_fixture_standing(Arc::new(Standing {
            owner: owner.clone(),
            revoked: revoked.clone(),
        }));
    (auth, revoked, provider)
}
