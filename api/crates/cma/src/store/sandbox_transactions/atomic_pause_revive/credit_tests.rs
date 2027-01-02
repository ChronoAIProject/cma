use crate::store::sandbox_mongo::start_transaction;
use crate::store::sandbox_mongo_integration_tests::{
    command_ledger_tests::{
        execution_tests::fixture_interruptible_command_execution, record, work_tests::live_request,
    },
    ready_workspace,
    sandbox_lifecycle_tests::active_pause_fixture_with,
};
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, AgentCommandAuthorizer, AgentCommandEnvelope, AgentCommandStore,
        AgentCommandWorker, AgentCommandWorkerStore, AgentResponseStatus,
        CommandAuthorizationError, CommandFailureCode, CommandLedgerError,
    },
    store::{AgentStore, WorkspaceStore, WorktreeStore},
    Agent, AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder, Sandbox,
    Worktree, WorktreeStatus,
};
use layer2_core::{Caller, RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{
    ConversationInput, ConversationInputSender, ConversationUpdate, PromptResponse,
    RuntimeOutputReceipt, RuntimeOutputSource, TurnStopReason,
};
use std::time::{Duration, UNIX_EPOCH};

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cma_core_store::credit_standing::{
    CreditAdmission, CreditObservation, CreditPreflight, CreditStart, CreditStopAction,
    CreditStopTarget, OwnerCreditStanding,
};
use cma_usage::credit_standing::{
    CreditStandingStore, CreditStandingStoreError, CreditState, StandingEvidence, StandingRead,
    StandingUpdate, CREDIT_STANDING_COLLECTION,
};
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{bson::doc, error::Result, Client, ClientSession};
use tokio::sync::oneshot;

use crate::store::credit_stop::{CreditInterruptReceipt, CreditPauseProgress};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture;

const ISSUER: &str = "https://identity.example";
const SERVICE: &str = "fixture-sandbox-billing";
const FENCES: &str = "credit_stop_fixture_fences";

struct Standing {
    payer: SubjectId,
    sandbox: SandboxId,
    database: mongodb::Database,
    allow_fence: AtomicBool,
    fenced: AtomicUsize,
    hold_fence: Mutex<Option<HeldFence>>,
}

struct HeldFence {
    read: oneshot::Sender<()>,
    proceed: oneshot::Receiver<()>,
}

fn standing_store(database: &mongodb::Database) -> CreditStandingStore {
    CreditStandingStore::new(database, ISSUER.into(), SERVICE.into())
}

async fn save_answer(
    database: &mongodb::Database,
    payer: &SubjectId,
    revision: u64,
    state: CreditState,
    episode: Option<u64>,
) {
    let now = u64::try_from(mongodb::bson::DateTime::now().timestamp_millis()).unwrap();
    assert!(matches!(
        standing_store(database)
            .record_answer(
                payer.as_str(),
                StandingEvidence {
                    revision,
                    state,
                    restricted_since_revision: episode,
                    exhausted_credit: false,
                    observed_at_ms: now,
                    valid_until_ms: now + 60_000,
                    low: episode.is_some(),
                },
                now,
            )
            .await
            .unwrap(),
        StandingUpdate::Stored(_)
    ));
}

#[async_trait::async_trait]
impl OwnerCreditStanding for Standing {
    fn credit_stop_service(&self) -> Option<&str> {
        Some(SERVICE)
    }

    async fn preflight(&self, _: &SubjectId, _: CreditStart) -> Result<CreditPreflight> {
        panic!("the stop path uses only the restriction refresh")
    }

    async fn read_admission_in_session(
        &self,
        _: &mut ClientSession,
        _: &SubjectId,
        _: &CreditPreflight,
        _: u64,
    ) -> Result<CreditAdmission> {
        panic!("the stop path must write its conditional standing fence")
    }

    async fn refresh_restriction(&self, payer: &SubjectId) -> Result<Option<CreditObservation>> {
        assert_eq!(payer, &self.payer);
        let standing = standing_store(&self.database)
            .read(payer.as_str())
            .await
            .unwrap();
        Ok(standing.last.and_then(|evidence| {
            evidence
                .restricted_since_revision
                .map(|episode| CreditObservation {
                    revision: evidence.revision,
                    restricted_since_revision: Some(episode),
                    observed_at_ms: evidence.observed_at_ms,
                    valid_until_ms: evidence.valid_until_ms,
                })
        }))
    }

    async fn fence_credit_stop_in_session(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        observation: CreditObservation,
        target: &CreditStopTarget,
        now_ms: u64,
    ) -> Result<bool> {
        assert_eq!(payer, &self.payer);
        assert_eq!(target.sandbox, self.sandbox);
        // A real write in the supplied session checks that refusal aborts
        // the same transaction that would otherwise publish the Pause.
        let database = session.client().database(self.database.name());
        database
            .collection::<mongodb::bson::Document>(FENCES)
            .insert_one(doc! { "revision": i64::try_from(observation.revision).unwrap() })
            .session(&mut *session)
            .await?;
        self.fenced.fetch_add(1, Ordering::SeqCst);
        if !self.allow_fence.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let store = standing_store(&database);
        let current = store
            .read_in_session(session, payer.as_str())
            .await
            .unwrap();
        let hold_fence = self.hold_fence.lock().unwrap().take();
        if let Some(hold) = hold_fence {
            hold.read.send(()).unwrap();
            hold.proceed.await.unwrap();
        }
        if current.highest_revision != observation.revision {
            return Ok(false);
        }
        store
            .fence_credit_stop_in_session(
                session,
                payer.as_str(),
                StandingRead::Refreshed(current),
                now_ms,
            )
            .await
            .map_err(|error| match error {
                CreditStandingStoreError::Driver(error) => error,
                error => mongodb::error::Error::custom(error),
            })
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_pause_requires_current_standing_and_replays_exact_target() {
    use layer2_core::resource_access::{
        OrganizationOwnershipEvidence, ResourceActor, ResourceOwner, ResourcePolicyRecord,
    };
    use CreditPauseProgress::*;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("credit_pause_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, _) = active_pause_fixture(&store, "credit").await;
    let database = client.database(&name);
    database.create_collection(FENCES).await.unwrap();
    database
        .create_collection(CREDIT_STANDING_COLLECTION)
        .await
        .unwrap();
    save_answer(
        &database,
        &active.owner,
        9,
        CreditState::Restricted,
        Some(7),
    )
    .await;
    let standing = Arc::new(Standing {
        payer: active.owner.clone(),
        sandbox: active.id.clone(),
        database: database.clone(),
        allow_fence: AtomicBool::new(false),
        fenced: AtomicUsize::new(0),
        hold_fence: Mutex::new(None),
    });
    store.install_credit_standing(standing.clone()).unwrap();
    let target = CreditStopTarget {
        sandbox: active.id.clone(),
        sandbox_created_at: active.created_at.clone(),
        runtime_generation: 1,
        action: CreditStopAction::Pause,
    };
    let authority = store
        .refresh_credit_pause(&active.owner)
        .await
        .unwrap()
        .unwrap();
    let initial_events = store.sandbox_events(&active.id, 0, 20).await.unwrap();
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[])
            .await
            .unwrap(),
        StandingUnconfirmed
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    assert_eq!(
        store.sandbox_events(&active.id, 0, 20).await.unwrap(),
        initial_events
    );
    let fences = database.collection::<mongodb::bson::Document>(FENCES);
    assert_eq!(fences.count_documents(doc! {}).await.unwrap(), 0);

    let wrong = CreditStopTarget {
        runtime_generation: 2,
        ..target.clone()
    };
    assert_eq!(
        store
            .admit_owner_credit_pause(&wrong, authority, &[])
            .await
            .unwrap(),
        TargetChanged
    );
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 1);

    let organizational = ResourcePolicyRecord {
        sandbox_id: active.id.clone(),
        sandbox_created_at: active.created_at.clone(),
        owner: ResourceOwner::Organization {
            subject: active.owner.clone(),
        },
        organization_evidence: Some(OrganizationOwnershipEvidence {
            organization: active.owner.clone(),
            issuer: ISSUER.into(),
            admitted_by: ResourceActor::Human {
                subject: SubjectId::new("fixture-admin"),
            },
            verified_at: active.created_at.clone(),
        }),
        revision: 1,
    };
    let policy = crate::store::resource_access::records::policy_document(&organizational).unwrap();
    store.resource_policies.insert_one(policy).await.unwrap();
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[])
            .await
            .unwrap(),
        TargetChanged
    );
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    store
        .resource_policies
        .delete_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap();

    standing.allow_fence.store(true, Ordering::SeqCst);
    let peer = Client::with_uri_str(uri).await.unwrap().database(&name);
    let (read, reached_fence) = oneshot::channel();
    let (resume, proceed) = oneshot::channel();
    *standing.hold_fence.lock().unwrap() = Some(HeldFence { read, proceed });
    let (pause, ()) = tokio::join!(
        store.admit_owner_credit_pause(&target, authority, &[]),
        async {
            tokio::time::timeout(std::time::Duration::from_secs(15), reached_fence)
                .await
                .expect("Pause reached its original-session standing read")
                .unwrap();
            save_answer(&peer, &active.owner, 10, CreditState::Normal, None).await;
            resume.send(()).unwrap();
        }
    );
    assert_eq!(pause.unwrap(), PendingDrain);
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[])
            .await
            .unwrap(),
        StandingUnconfirmed
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    assert_eq!(
        store.sandbox_events(&active.id, 0, 20).await.unwrap(),
        initial_events
    );
    assert_eq!(fences.count_documents(doc! {}).await.unwrap(), 0);
    save_answer(&peer, &active.owner, 11, CreditState::Restricted, Some(11)).await;
    let authority = store
        .refresh_credit_pause(&active.owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[])
            .await
            .unwrap(),
        Admitted
    );
    let pausing = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(pausing.status, layer2_core::sandbox::SandboxStatus::Pausing);
    let events = store.sandbox_events(&active.id, 0, 20).await.unwrap();
    assert_eq!(events.len(), initial_events.len() + 1);
    let row = store
        .sandboxes
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "credit_stop");

    save_answer(&peer, &active.owner, 12, CreditState::Restricted, Some(11)).await;
    let same_episode = store
        .refresh_credit_pause(&active.owner)
        .await
        .unwrap()
        .unwrap();
    standing.allow_fence.store(false, Ordering::SeqCst);
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, same_episode, &[])
            .await
            .unwrap(),
        Admitted
    );
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 4);
    assert_eq!(fences.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(pausing));
    assert_eq!(
        store.sandbox_events(&active.id, 0, 20).await.unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_pause_verifies_exact_settled_interrupt() {
    use CreditPauseProgress::PendingDrain;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("credit_pause_receipt_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, agents) = active_pause_fixture(&store, "credit-receipt").await;
    let database = client.database(&name);
    database.create_collection(FENCES).await.unwrap();
    database
        .create_collection(CREDIT_STANDING_COLLECTION)
        .await
        .unwrap();
    save_answer(
        &database,
        &active.owner,
        9,
        CreditState::Restricted,
        Some(7),
    )
    .await;
    let standing = Arc::new(Standing {
        payer: active.owner.clone(),
        sandbox: active.id.clone(),
        database,
        allow_fence: AtomicBool::new(true),
        fenced: AtomicUsize::new(0),
        hold_fence: Mutex::new(None),
    });
    store.install_credit_standing(standing.clone()).unwrap();
    let authority = store
        .refresh_credit_pause(&active.owner)
        .await
        .unwrap()
        .unwrap();
    let target = CreditStopTarget {
        sandbox: active.id.clone(),
        sandbox_created_at: active.created_at.clone(),
        runtime_generation: 1,
        action: CreditStopAction::Pause,
    };
    let receipt = CreditInterruptReceipt {
        agent: agents[0].id.clone(),
        agent_created_at: agents[0].created_at.clone(),
        agent_runtime_generation: 1,
        turn: 9,
        command: layer2_core::ids::AgentCommandId("missing-interrupt".into()),
    };
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[receipt])
            .await
            .unwrap(),
        PendingDrain
    );
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 0);
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    client.database(&name).drop().await.unwrap();
}

struct InterruptFixture {
    uri: String,
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    sandbox: Sandbox,
    execution: Arc<crate::commands::ResourceCommandExecution>,
    source: AdmittedAgentCommand,
    cancels: Arc<AtomicUsize>,
}

impl InterruptFixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
        let client = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("credit_interrupt_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        store.install_sandbox_admission_routing_fixture().unwrap();
        database.create_collection(FENCES).await.unwrap();
        database
            .create_collection(CREDIT_STANDING_COLLECTION)
            .await
            .unwrap();
        let (sandbox, agents) = active_pause_fixture_with(&store, "credit_interrupt", |agent| {
            agent.capabilities = RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Interrupt,
            ]);
        })
        .await;
        let agent = &agents[0];
        let workspace = ready_workspace(&sandbox, agent.workspace_id.as_str(), "credit-interrupt");
        store.create_workspace(workspace).await.unwrap();
        store
            .create_worktree(Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: agent.workspace_id.clone(),
                sandbox_id: sandbox.id.clone(),
                owner: sandbox.owner.clone(),
                name: "credit-interrupt-worktree".into(),
                path: "/home/cma/project/.worktrees/credit".into(),
                branch: "cma/credit".into(),
                base_commit: "0123456789abcdef".into(),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            })
            .await
            .unwrap();

        let cancels = Arc::new(AtomicUsize::new(0));
        let count = cancels.clone();
        let input = ConversationInputSender::spawn(4, move |input| {
            if matches!(input, ConversationInput::Cancel) {
                count.fetch_add(1, Ordering::SeqCst);
            }
            async { Ok(()) }
        });
        let (execution, _) = fixture_interruptible_command_execution(&store, agent, input);
        let source = record(
            store
                .reserve_command(live_request(agent, &sandbox, "source"))
                .await
                .unwrap(),
        );

        Self {
            uri,
            database,
            store,
            sandbox,
            execution,
            source,
            cancels,
        }
    }

    async fn start_turn(&self) -> (Agent, CreditStopTarget, Arc<Standing>) {
        let worker = AgentCommandWorker::new(
            self.store.clone(),
            self.execution.clone(),
            "credit-source".into(),
        )
        .unwrap();
        let envelope = &self.source.receipt.envelope;
        worker.run_scheduled(&envelope.command_id).await.unwrap();
        drop(worker);

        let active = self
            .store
            .get_agent(&envelope.agent_id)
            .await
            .unwrap()
            .unwrap();
        let turn = active
            .conversation
            .active_turn
            .expect("source was published");
        let generation = active.conversation.runtime_generation.unwrap();
        let standing = Arc::new(Standing {
            payer: self.sandbox.owner.clone(),
            sandbox: self.sandbox.id.clone(),
            database: self.database.clone(),
            allow_fence: AtomicBool::new(true),
            fenced: AtomicUsize::new(0),
            hold_fence: Mutex::new(None),
        });
        save_answer(
            &self.database,
            &self.sandbox.owner,
            9,
            CreditState::Restricted,
            Some(7),
        )
        .await;
        self.store
            .install_credit_standing(standing.clone())
            .unwrap();
        let target = CreditStopTarget {
            sandbox: self.sandbox.id.clone(),
            sandbox_created_at: self.sandbox.created_at.clone(),
            runtime_generation: 1,
            action: CreditStopAction::Interrupt {
                agent: active.id.clone(),
                agent_created_at: active.created_at.clone(),
                agent_runtime_generation: generation,
                turn,
            },
        };
        (active, target, standing)
    }
}

struct InternalOnly;

#[async_trait::async_trait]
impl AgentCommandAuthorizer for InternalOnly {
    async fn authorize_command(
        &self,
        _: &AgentCommandEnvelope,
    ) -> std::result::Result<Caller, CommandAuthorizationError> {
        panic!("the committed credit Interrupt must not request personal custody");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_authority_uses_the_committed_target_after_top_up() {
    let fixture = InterruptFixture::new().await;
    assert_eq!(
        fixture
            .store
            .read_credit_interrupt_authority(&fixture.source)
            .await
            .unwrap(),
        None
    );
    let (agent, target, standing) = fixture.start_turn().await;
    let turn = agent.conversation.active_turn.unwrap();
    let generation = agent.conversation.runtime_generation.unwrap();
    let InterruptFixture {
        uri,
        database,
        store,
        sandbox,
        mut execution,
        source,
        cancels,
    } = fixture;
    let observed = store
        .refresh_credit_pause(&sandbox.owner)
        .await
        .unwrap()
        .unwrap();
    let mut wrong_generation = target.clone();
    let CreditStopAction::Interrupt {
        agent_runtime_generation,
        ..
    } = &mut wrong_generation.action
    else {
        unreachable!();
    };
    *agent_runtime_generation += 1;
    assert!(matches!(
        store
            .reserve_credit_interrupt(&wrong_generation, observed)
            .await
            .unwrap(),
        crate::store::credit_stop::CreditInterruptProgress::TargetChanged
    ));
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 0);
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        crate::store::credit_stop::CreditInterruptProgress::Pending
    ));
    let row = store
        .agent_commands
        .find_one(doc! { "turn_cancel.credit_stop.payer": sandbox.owner.as_str() })
        .await
        .unwrap()
        .unwrap();
    let saved = crate::store::agent_commands::records::read(&row).unwrap();
    let exact = store
        .read_credit_interrupt_authority(&saved)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exact.target, target);
    assert_eq!(exact.payer, sandbox.owner);
    assert_eq!(exact.service, SERVICE);
    assert_eq!(exact.episode, 7);
    assert_eq!(
        exact.response.response_id,
        source.receipt.response_id.unwrap()
    );
    assert_eq!(exact.response.turn_sequence, turn);

    let command_filter = doc! { "_id": saved.receipt.envelope.command_id.as_str() };
    let mut invalid_reservation = row.clone();
    invalid_reservation
        .get_document_mut("turn_cancel")
        .unwrap()
        .insert("credit_stop", "unreadable reservation");
    let mut orphan_dispatch = row.clone();
    let cancel = orphan_dispatch.get_document_mut("turn_cancel").unwrap();
    cancel.remove("credit_stop");
    cancel.insert("credit_stop_dispatch", true);
    let mut invalid_dispatch = row.clone();
    invalid_dispatch
        .get_document_mut("turn_cancel")
        .unwrap()
        .insert("credit_stop_dispatch", true);
    for malformed in [invalid_reservation, orphan_dispatch, invalid_dispatch] {
        assert_eq!(crate::store::agent_commands::records::read(&malformed).unwrap(), saved);
        assert_eq!(
            store.agent_commands.replace_one(command_filter.clone(), malformed)
                .await.unwrap().matched_count,
            1,
        );
        assert_eq!(
            store.read_credit_interrupt_authority(&saved).await,
            Err(CommandLedgerError::Corrupt),
        );
    }
    assert_eq!(
        store.agent_commands.replace_one(command_filter, row).await.unwrap().matched_count,
        1,
    );
    assert_eq!(
        store.read_credit_interrupt_authority(&saved).await.unwrap().as_ref(),
        Some(&exact),
    );

    let peer = Client::with_uri_str(uri)
        .await
        .unwrap()
        .database(database.name());
    save_answer(&peer, &sandbox.owner, 10, CreditState::Normal, None).await;
    assert!(store
        .refresh_credit_pause(&sandbox.owner)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        crate::store::credit_stop::CreditInterruptProgress::Pending
    ));
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 1);
    let mut session = database.client().start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert_eq!(
        store
            .read_credit_interrupt_authority_in_session(&saved, &mut session)
            .await
            .unwrap(),
        Some(exact)
    );
    session.abort_transaction().await.unwrap();

    let mut altered = saved.clone();
    altered
        .receipt
        .envelope
        .source
        .reference
        .push_str("-different");
    assert_eq!(
        store.read_credit_interrupt_authority(&altered).await,
        Err(CommandLedgerError::StaleClaim)
    );
    let mut extended = saved.clone();
    let deadline = layer2_core::seconds_from_rfc3339(&saved.queue_deadline).unwrap();
    extended.queue_deadline =
        layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(deadline + 60));
    assert_eq!(
        store.read_credit_interrupt_authority(&extended).await,
        Err(CommandLedgerError::StaleClaim)
    );
    assert_eq!(
        store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .active_turn,
        Some(turn)
    );
    Arc::get_mut(&mut execution).unwrap().authority = Arc::new(InternalOnly);
    let worker =
        AgentCommandWorker::new(store.clone(), execution, "credit-interrupt".into()).unwrap();
    let command = &saved.receipt.envelope.command_id;
    worker.run_scheduled(command).await.unwrap();
    let dispatched = store.get_command(command).await.unwrap().unwrap();
    assert_eq!(dispatched.receipt, saved.receipt);
    assert_eq!(dispatched.queue_deadline, saved.queue_deadline);
    let dispatch = dispatched.work.dispatch.unwrap();
    assert_eq!(dispatch.turn_sequence, turn);
    assert_eq!(dispatch.runtime_generation, generation);
    let row = store
        .agent_commands
        .find_one(doc! { "_id": command.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("turn_cancel")
            .unwrap()
            .get("credit_stop_dispatch"),
        Some(&mongodb::bson::serialize_to_bson(&dispatch).unwrap())
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! { "command_id": command.as_str() })
            .await
            .unwrap(),
        0
    );
    worker.run_scheduled(command).await.unwrap();
    assert_eq!(cancels.load(Ordering::SeqCst), 1);
    let mut different_dispatch = dispatch.clone();
    different_dispatch.runtime_generation += 1;
    store
        .agent_commands
        .update_one(
            doc! { "_id": command.as_str() },
            doc! { "$set": { "turn_cancel.credit_stop_dispatch":
                mongodb::bson::serialize_to_bson(&different_dispatch).unwrap() } },
        )
        .await
        .unwrap();
    assert_eq!(
        store.read_credit_interrupt_authority(&saved).await,
        Err(CommandLedgerError::Corrupt)
    );
    store
        .agent_commands
        .update_one(
            doc! { "_id": command.as_str() },
            doc! { "$unset": { "turn_cancel.credit_stop_dispatch": "" } },
        )
        .await
        .unwrap();
    assert_eq!(
        store.read_credit_interrupt_authority(&saved).await,
        Err(CommandLedgerError::Corrupt)
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_retry_refuses_a_newer_yes() {
    use cma_core_store::credit_standing::owner_pause::CreditInterruptProgress::{
        Pending, StandingUnconfirmed,
    };

    let fixture = InterruptFixture::new().await;
    let (_, target, _) = fixture.start_turn().await;
    let store = &fixture.store;
    let payer = &fixture.sandbox.owner;
    let observed = store.refresh_credit_pause(payer).await.unwrap().unwrap();
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        Pending
    ));
    let initial = latest_credit_interrupt(store, payer).await;
    let refused =
        reject_credit_interrupt(store, &initial, CommandFailureCode::AuthorityRevoked).await;

    let peer = Client::with_uri_str(&fixture.uri)
        .await
        .unwrap()
        .database(fixture.database.name());
    save_answer(&peer, payer, 10, CreditState::Normal, None).await;
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        StandingUnconfirmed
    ));
    assert_eq!(latest_credit_interrupt(store, payer).await, refused);
    assert_eq!(
        store
            .agent_commands
            .count_documents(credit_interrupts(payer))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        fixture
            .database
            .collection::<mongodb::bson::Document>(FENCES)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1,
        "the refused successor must roll back its standing-fence write"
    );
    assert_eq!(fixture.cancels.load(Ordering::SeqCst), 0);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_successor_reaches_pause_after_the_exact_cutoff() {
    use cma_core_store::credit_standing::owner_pause::CreditInterruptProgress::{Pending, Settled};

    let fixture = InterruptFixture::new().await;
    let (active, target, _) = fixture.start_turn().await;
    let InterruptFixture {
        database,
        store,
        sandbox,
        mut execution,
        cancels,
        ..
    } = fixture;
    let payer = &sandbox.owner;
    let observed = store.refresh_credit_pause(payer).await.unwrap().unwrap();
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        Pending
    ));
    let mut saved = latest_credit_interrupt(&store, payer).await;
    for (index, code) in [
        CommandFailureCode::AuthorityRevoked,
        CommandFailureCode::QueueTimeout,
    ]
    .into_iter()
    .enumerate()
    {
        let old = saved.receipt.envelope.command_id.clone();
        let refused = reject_credit_interrupt(&store, &saved, code).await;
        let (first, second) = tokio::join!(
            store.reserve_credit_interrupt(&target, observed),
            store.reserve_credit_interrupt(&target, observed),
        );
        assert!(matches!(first.unwrap(), Pending));
        assert!(matches!(second.unwrap(), Pending));
        saved = latest_credit_interrupt(&store, payer).await;
        assert_ne!(saved.receipt.envelope.command_id, old);
        assert_eq!(saved.status, AgentResponseStatus::Queued);
        assert_eq!(store.get_command(&old).await.unwrap(), Some(refused));
        assert_eq!(
            store
                .agent_commands
                .count_documents(credit_interrupts(payer))
                .await
                .unwrap(),
            index as u64 + 2
        );
    }
    let authority = store
        .read_credit_interrupt_authority(&saved)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(authority.target, target);
    let command = &saved.receipt.envelope.command_id;
    Arc::get_mut(&mut execution).unwrap().authority = Arc::new(InternalOnly);
    let worker =
        AgentCommandWorker::new(store.clone(), execution, "credit-interrupt".into()).unwrap();
    worker.run_scheduled(command).await.unwrap();
    worker.run_scheduled(command).await.unwrap();
    assert_eq!(cancels.load(Ordering::SeqCst), 1);
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        Pending
    ));
    assert_eq!(
        store
            .agent_commands
            .count_documents(credit_interrupts(payer))
            .await
            .unwrap(),
        3
    );

    let (acks, _receiver) = tokio::sync::mpsc::channel(1);
    let receipt = RuntimeOutputReceipt::new(
        RuntimeOutputSource {
            stream_id: "d1e88b46-2faf-48da-8db1-c735ac8d7630".into(),
            cursor: 1,
            native_conversation_id: active.conversation.conversation_id.clone().unwrap(),
            payload_sha256: "a".repeat(64),
        },
        acks,
    );
    let update = ConversationUpdate::RuntimeOutput {
        receipt,
        update: Some(
            Box::new(ConversationUpdate::TurnEnded(PromptResponse::new(
                TurnStopReason::Cancelled,
            )))
            .into(),
        ),
    };
    let output = DurableAgentUpdateRecorder::new(store.clone())
        .record_output(
            &active.id,
            active.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &update,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert!(output.outcome.turn_closed);
    let completed = store.get_command(command).await.unwrap().unwrap();
    assert_eq!(completed.status, AgentResponseStatus::Completed);
    assert_eq!(completed.receipt, saved.receipt);
    let Settled(cutoff) = store
        .reserve_credit_interrupt(&target, observed)
        .await
        .unwrap()
    else {
        panic!("the successor must retain the exact interrupted cutoff");
    };
    assert_eq!(&cutoff.command, command);

    save_answer(&database, payer, 9, CreditState::Restricted, Some(7)).await;
    let fresh = store.refresh_credit_pause(payer).await.unwrap().unwrap();
    let pause = CreditStopTarget {
        action: CreditStopAction::Pause,
        ..target
    };
    assert_eq!(
        store
            .admit_owner_credit_pause(&pause, fresh, &[cutoff])
            .await
            .unwrap(),
        CreditPauseProgress::Admitted
    );
    assert_eq!(
        store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        layer2_core::sandbox::SandboxStatus::Pausing
    );
    assert_eq!(cancels.load(Ordering::SeqCst), 1);
    database.drop().await.unwrap();
}

fn credit_interrupts(payer: &SubjectId) -> mongodb::bson::Document {
    doc! { "turn_cancel.credit_stop.payer": payer.as_str() }
}

async fn latest_credit_interrupt(
    store: &MongoSandboxStore,
    payer: &SubjectId,
) -> AdmittedAgentCommand {
    let row = store
        .agent_commands
        .find_one(credit_interrupts(payer))
        .sort(doc! { "_id": -1 })
        .await
        .unwrap()
        .unwrap();
    crate::store::agent_commands::records::read(&row).unwrap()
}

async fn reject_credit_interrupt(
    store: &MongoSandboxStore,
    saved: &AdmittedAgentCommand,
    code: CommandFailureCode,
) -> AdmittedAgentCommand {
    let id = &saved.receipt.envelope.command_id;
    let now = match code {
        CommandFailureCode::QueueTimeout => saved.queue_deadline.clone(),
        _ => layer2_core::now_rfc3339(),
    };
    // Old ordinary authorization and current queue expiry use this same terminal writer.
    store
        .reject_unclaimed_command(id, saved.revision, code, now)
        .await
        .unwrap();
    let refused = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(refused.receipt, saved.receipt);
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(refused.work.failure.as_ref().unwrap().code, code);
    assert!(refused.work.dispatch.is_none());
    assert!(refused.work.lease.is_none());
    refused
}

#[test]
fn credit_pause_drain_reads_the_persisted_work_and_delivery_slots() {
    use super::credit::drain_ready;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use layer2_core::profiles::{SkillRef, SkillSource};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{
        AgentCleanupDebt, AgentOperationIntent, AgentOperationRecord, AgentSkillInstallStatus,
        AgentSkillInstallation, FirstMessageRecord,
    };
    use layer2_core::SkillId;

    let parent = active_sandbox("sbx_credit_drain");
    let mut agent = ready_agent(&parent, "agt_credit_drain");
    let at = "2026-11-01T00:00:00Z";
    let mut first = FirstMessageRecord::new("origin", "first message", at).unwrap();
    agent.conversation.first_message = Some(first.clone());
    assert!(drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());

    first.fence_dispatch(1, 1, at.into()).unwrap();
    agent.conversation.first_message = Some(first);
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());

    agent.conversation.first_message = None;
    let intent = AgentOperationIntent::SendMessage {
        payload_sha256: "b".repeat(64),
    };
    let mut operation = AgentOperationRecord::new(1, 1, 1, intent, at.into()).unwrap();
    agent.conversation.operation = Some(operation.clone());
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());

    operation.mark_write_confirmed(at.into()).unwrap();
    agent.conversation.operation = Some(operation);
    assert!(drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    agent.work.cleanup_not_before = Some(at.into());
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    agent.work.cleanup_not_before = None;
    agent.work.cleanup_debt.push(AgentCleanupDebt::worktree(
        "test-worktree-add".into(),
        "a".repeat(64),
    ));
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    agent.work.cleanup_debt.clear();

    let lease = ActiveOpLease::successor(
        None,
        "test-agent-control".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        1000,
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease));
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    agent.hydrate_operation_lease(None);
    assert!(drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());

    let skill = |name: &str| {
        AgentSkillInstallation::new(SkillRef {
            source: SkillSource::Ornn,
            id: SkillId::new(name),
            version: Some("1.0.0".into()),
        })
    };
    agent.work.live_skills.push(skill("earlier"));
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    let mut later = skill("later");
    later.status = AgentSkillInstallStatus::Failed;
    agent.work.live_skills.push(later);
    assert!(drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
    agent.work.live_skills.last_mut().unwrap().status = AgentSkillInstallStatus::Pending;
    assert!(!drain_ready(&parent, std::slice::from_ref(&agent), &[]).unwrap());
}
