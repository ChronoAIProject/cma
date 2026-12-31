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
        self.database
            .collection::<mongodb::bson::Document>(FENCES)
            .insert_one(doc! { "revision": i64::try_from(observation.revision).unwrap() })
            .session(session)
            .await?;
        self.fenced.fetch_add(1, Ordering::SeqCst);
        if !self.allow_fence.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let store = standing_store(&session.client().database(self.database.name()));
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
    let client = Client::with_uri_str(uri).await.unwrap();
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
    use crate::store::sandbox_mongo::start_transaction;
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
        record, work_tests::live_request,
    };
    use layer2_core::sandbox::{
        agent_io::{
            AgentCommandStore, AgentCommandWorkerStore, CommandClaimRequest, CommandLedgerError,
        },
        store::{
            AgentConversationMutation, AgentConversationStore, AgentStore, SandboxMutationGuard,
        },
        AgentLogKind, AgentOperationDelivery, AgentOperationIntent, AgentOperationKind,
        AgentOperationRecord, AgentStatus,
    };
    use std::time::{Duration, SystemTime};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("credit_interrupt_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    database.create_collection(FENCES).await.unwrap();
    database
        .create_collection(CREDIT_STANDING_COLLECTION)
        .await
        .unwrap();
    let (sandbox, agents) = active_pause_fixture(&store, "credit_interrupt").await;
    let agent = &agents[0];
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
    let now = SystemTime::now();
    let claimed = store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "credit-interrupt-fixture".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
        })
        .await
        .unwrap()
        .unwrap();
    let claim = claimed.work.lease.unwrap().claim;
    let at = layer2_core::now_rfc3339();
    let mut working = agent.clone();
    let sequence = agent.conversation.last_seq + 1;
    let turn = sequence + 1;
    let generation = agent.conversation.runtime_generation.unwrap();
    working
        .transition(AgentStatus::Working, at.clone(), None)
        .unwrap();
    working.conversation.active_turn = Some(turn);
    working.conversation.operation = Some(
        AgentOperationRecord::new(
            sequence,
            generation,
            turn,
            AgentOperationIntent::send_message("Inspect this."),
            at.clone(),
        )
        .unwrap(),
    );
    working.conversation.last_seq += 4;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: Some(claim.clone()),
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(&sandbox)),
            expected_agent_revision: agent.revision,
            expected_last_seq: agent.conversation.last_seq,
            runtime_generation: generation,
            agent: working,
            appended_at: at,
            agent_logs: vec![
                AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: sequence,
                    operation: AgentOperationKind::SendMessage,
                    state: AgentOperationDelivery::DispatchFenced,
                },
                AgentLogKind::TurnStarted {
                    model: Some(agent.settings().model),
                    turn_sequence: turn,
                    origin_key: Some(format!("command:{}", claim.command_id.as_str())),
                },
                AgentLogKind::OwnerMessage {
                    content: "Inspect this.".into(),
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Ready,
                    to: AgentStatus::Working,
                },
            ],
        })
        .await
        .unwrap();
    store
        .release_command_claim(&claim, layer2_core::now_rfc3339())
        .await
        .unwrap();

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

    let peer = Client::with_uri_str(uri).await.unwrap().database(&name);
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
    let mut extended = saved;
    extended.queue_deadline = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(600));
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
    database.drop().await.unwrap();
}
