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

    standing.allow_fence.store(false, Ordering::SeqCst);
    assert_eq!(
        store
            .admit_owner_credit_pause(&target, authority, &[])
            .await
            .unwrap(),
        Admitted
    );
    assert_eq!(standing.fenced.load(Ordering::SeqCst), 4);
    assert_eq!(fences.count_documents(doc! {}).await.unwrap(), 1);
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_authority_uses_the_committed_target_after_top_up() {
    credit_interrupt_retry_fixture(RetryFixture::TopUpAfterOriginal).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_retry_refuses_a_newer_yes() {
    credit_interrupt_retry_fixture(RetryFixture::TopUpBeforeSuccessor).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_interrupt_successor_reaches_pause_after_the_exact_cutoff() {
    credit_interrupt_retry_fixture(RetryFixture::RemainRestricted).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RetryFixture {
    TopUpAfterOriginal,
    TopUpBeforeSuccessor,
    RemainRestricted,
}

async fn credit_interrupt_retry_fixture(scenario: RetryFixture) {
    use crate::store::sandbox_mongo::start_transaction;
    use crate::store::sandbox_mongo_integration_tests::{
        command_ledger_tests::{
            execution_tests::fixture_interruptible_command_execution, record,
            work_tests::live_request,
        },
        ready_workspace,
        sandbox_lifecycle_tests::active_pause_fixture_with,
    };
    use layer2_core::sandbox::{
        agent_io::{
            AgentCommandAuthorizer, AgentCommandEnvelope, AgentCommandStore, AgentCommandWorker,
            AgentCommandWorkerStore, AgentResponseStatus, CommandAuthorizationError,
            CommandFailureCode, CommandLedgerError,
        },
        store::{AgentStore, WorkspaceStore, WorktreeStore},
        AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder, Worktree,
        WorktreeStatus,
    };
    use layer2_core::{Caller, RuntimeCapabilities, RuntimeCapability};
    use layer3_adapter::{
        ConversationInput, ConversationInputSender, ConversationUpdate, PromptResponse,
        RuntimeOutputReceipt, RuntimeOutputSource, TurnStopReason,
    };
    use std::time::{Duration, UNIX_EPOCH};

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
    let (mut execution, _) = fixture_interruptible_command_execution(&store, agent, input);
    let source = record(
        store
            .reserve_command(live_request(agent, &sandbox, "source"))
            .await
            .unwrap(),
    );
    assert_eq!(
        store
            .read_credit_interrupt_authority(&source)
            .await
            .unwrap(),
        None
    );
    let worker =
        AgentCommandWorker::new(store.clone(), execution.clone(), "credit-source".into()).unwrap();
    worker
        .run_scheduled(&source.receipt.envelope.command_id)
        .await
        .unwrap();
    drop(worker);

    let active = store.get_agent(&agent.id).await.unwrap().unwrap();
    let turn = active
        .conversation
        .active_turn
        .expect("source was published");
    let generation = active.conversation.runtime_generation.unwrap();

    let standing = Arc::new(Standing {
        payer: sandbox.owner.clone(),
        sandbox: sandbox.id.clone(),
        database: database.clone(),
        allow_fence: AtomicBool::new(true),
        fenced: AtomicUsize::new(0),
        hold_fence: Mutex::new(None),
    });
    save_answer(
        &database,
        &sandbox.owner,
        9,
        CreditState::Restricted,
        Some(7),
    )
    .await;
    store.install_credit_standing(standing.clone()).unwrap();
    let target = CreditStopTarget {
        sandbox: sandbox.id.clone(),
        sandbox_created_at: sandbox.created_at.clone(),
        runtime_generation: 1,
        action: CreditStopAction::Interrupt {
            agent: agent.id.clone(),
            agent_created_at: agent.created_at.clone(),
            agent_runtime_generation: generation,
            turn,
        },
    };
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
    let family = doc! { "turn_cancel.credit_stop.payer": sandbox.owner.as_str() };
    let row = store
        .agent_commands
        .find_one(&family)
        .await
        .unwrap()
        .unwrap();
    let mut saved = crate::store::agent_commands::records::read(&row).unwrap();
    let peer = Client::with_uri_str(uri).await.unwrap().database(&name);
    let refusals: &[CommandFailureCode] = match scenario {
        RetryFixture::TopUpAfterOriginal => &[],
        RetryFixture::TopUpBeforeSuccessor | RetryFixture::RemainRestricted => &[
            CommandFailureCode::AuthorityRevoked,
            CommandFailureCode::QueueTimeout,
        ],
    };
    for (index, &code) in refusals.iter().enumerate() {
        let old = saved.receipt.envelope.command_id.clone();
        let now = match code {
            CommandFailureCode::QueueTimeout => saved.queue_deadline.clone(),
            _ => layer2_core::now_rfc3339(),
        };
        // The old worker's ordinary authorization and the current queue expiry
        // both use this exact unclaimed terminal writer.
        store
            .reject_unclaimed_command(&old, saved.revision, code, now)
            .await
            .unwrap();
        let refused = store.get_command(&old).await.unwrap().unwrap();
        assert_eq!(refused.receipt, saved.receipt);
        assert_eq!(refused.status, AgentResponseStatus::Failed);
        assert_eq!(refused.work.failure.as_ref().unwrap().code, code);
        assert!(refused.work.dispatch.is_none());
        assert!(refused.work.lease.is_none());
        if scenario == RetryFixture::TopUpBeforeSuccessor {
            save_answer(&peer, &sandbox.owner, 10, CreditState::Normal, None).await;
            assert!(matches!(
                store
                    .reserve_credit_interrupt(&target, observed)
                    .await
                    .unwrap(),
                crate::store::credit_stop::CreditInterruptProgress::StandingUnconfirmed
            ));
            assert_eq!(
                store.agent_commands.count_documents(&family).await.unwrap(),
                1
            );
            assert_eq!(store.get_command(&old).await.unwrap(), Some(refused));
            assert_eq!(cancels.load(Ordering::SeqCst), 0);
            database.drop().await.unwrap();
            return;
        }
        assert!(matches!(
            store
                .reserve_credit_interrupt(&target, observed)
                .await
                .unwrap(),
            crate::store::credit_stop::CreditInterruptProgress::Pending
        ));
        let row = store
            .agent_commands
            .find_one(&family)
            .sort(doc! { "_id": -1 })
            .await
            .unwrap()
            .unwrap();
        saved = crate::store::agent_commands::records::read(&row).unwrap();
        assert_ne!(saved.receipt.envelope.command_id, old);
        assert_eq!(saved.status, AgentResponseStatus::Queued);
        assert_eq!(store.get_command(&old).await.unwrap(), Some(refused));
        assert_eq!(
            store.agent_commands.count_documents(&family).await.unwrap(),
            index as u64 + 2
        );
    }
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

    if scenario == RetryFixture::TopUpAfterOriginal {
        save_answer(&peer, &sandbox.owner, 10, CreditState::Normal, None).await;
        assert!(store
            .refresh_credit_pause(&sandbox.owner)
            .await
            .unwrap()
            .is_none());
    }
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        crate::store::credit_stop::CreditInterruptProgress::Pending
    ));
    let attempts = refusals.len() + 1;
    assert_eq!(standing.fenced.load(Ordering::SeqCst), attempts);
    let mut session = client.start_session().await.unwrap();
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
    assert!(matches!(
        store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap(),
        crate::store::credit_stop::CreditInterruptProgress::Pending
    ));
    assert_eq!(
        store.agent_commands.count_documents(&family).await.unwrap(),
        attempts as u64
    );
    if scenario == RetryFixture::RemainRestricted {
        let (acks, _receiver) = tokio::sync::mpsc::channel(1);
        let receipt = RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: "credit-interrupt-test".into(),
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
                &agent.id,
                generation,
                &mut AgentMessageAssembly::default(),
                &update,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        assert!(output.outcome.turn_closed);
        let completed = store.get_command(command).await.unwrap().unwrap();
        assert_eq!(completed.status, AgentResponseStatus::Completed);
        let crate::store::credit_stop::CreditInterruptProgress::Settled(cutoff) = store
            .reserve_credit_interrupt(&target, observed)
            .await
            .unwrap()
        else {
            panic!("the successor must retain the exact interrupted cutoff");
        };
        save_answer(&peer, &sandbox.owner, 9, CreditState::Restricted, Some(7)).await;
        let fresh = store
            .refresh_credit_pause(&sandbox.owner)
            .await
            .unwrap()
            .unwrap();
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
        return;
    }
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
