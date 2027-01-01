//! Revive timeout rollback: the R2 proof must fence the exact retained
//! runtime before its publication fails the admitted wake command.

use super::effect_boxes::rollback_publication;
use super::*;
use futures_util::future::LocalBoxFuture;

/// The admitted Revive after its deadline R1 and the seeded starting Agent.
struct WakeTimeoutFixture {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    custody: MongoSandboxCredentialStore,
    peer: MongoSandboxStore,
    at: String,
    followup_image: String,
    reviving: Sandbox,
    agents: [Agent; 3],
    command: layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    mint: crate::sandbox::CredentialIssuance,
    debts: mongodb::Collection<mongodb::bson::Document>,
    debt_filter: mongodb::bson::Document,
    adapter: Arc<RetainedRuntimeObservation>,
    source: layer3_adapter::RuntimeAdoptionRequest,
    permit: layer3_adapter::RuntimeTransitionPermit,
    rollback: crate::sandbox::worker::fenced_timeout::OperationContext,
    current: Sandbox,
    starting: Agent,
    startup: mongodb::bson::Document,
    starting_rows: mongodb::Collection<mongodb::bson::Document>,
    starting_filter: mongodb::bson::Document,
    worker: Arc<SandboxWorker>,
}

pub(super) async fn revive_timeout_fences_before_failing_wake_command_scenario() {
    let fixture = wake_timeout_setup().await;
    wake_timeout_rollback(fixture).await;
}

/// Each phase starts in its own synchronous frame, so the setup poll frame
/// has returned before the rollback and publication phase runs.
fn wake_timeout_setup() -> LocalBoxFuture<'static, WakeTimeoutFixture> {
    Box::pin(admit_wake_timeout_rollback())
}

fn wake_timeout_rollback(fixture: WakeTimeoutFixture) -> LocalBoxFuture<'static, ()> {
    Box::pin(publish_wake_timeout_rollback(fixture))
}

async fn admit_wake_timeout_rollback() -> WakeTimeoutFixture {
    use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
    use mongodb::bson::{doc, Document};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let database = format!("b3_revive_timeout_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &database).await;
    let peer_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let peer = MongoSandboxStore::open(&peer_client, &database)
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let followup_image = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
    let (reviving, agents) = store
        .admit_retained_reopen_slots(&at, &followup_image, Some(&at))
        .await;
    let agent = &agents[0];
    let command = store
        .reserve_retained_reopen_fixture_command(&reviving, agent)
        .await;
    let lease = reviving.operation_lease().unwrap();
    let phases = store.sandbox_phases("reviving");
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let operation = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let mint = CredentialIssuance {
        operation_id: operation.keys().credential_issuance_key().to_string(),
        sandbox_id: reviving.id.clone(),
        owner: reviving.owner.clone(),
        generation: reviving.credential.next_generation().unwrap(),
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: operation.lease.owner_member.clone(),
        original_fence: operation.lease.originating_fence(),
        created_at: at.clone(),
        next_check_at: at.clone(),
        state: IssuanceState::Unknown,
    };
    assert!(custody
        .reserve_issued_credential(
            &reviving,
            CredentialIssuanceFence::Revive(&operation),
            &mint
        )
        .await
        .unwrap());
    let debts = client
        .database(&database)
        .collection::<Document>("outbox_debts");
    let debt_key = operation
        .keys()
        .compensation_debt_key(layer2_core::CompensationDebtKind::CredentialRevoke);
    let debt_filter = doc! {"_id": &debt_key};
    let adapter = Arc::new(RetainedRuntimeObservation::default());
    let source = crate::sandbox::runtime_attachment::retained_runtime_request(
        &reviving,
        reviving.retained_runtime_binding().unwrap(),
        "test",
    )
    .unwrap();
    let resume_key = operation.keys().supervisor_operation_key("revive.resume");
    let permit = adapter
        .prepare_runtime_transition(
            &source,
            resume_key.as_str(),
            layer3_adapter::RuntimeTransitionAction::Resume,
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .retained_transition_permit(&operation, &reviving, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit.clone()))
    );

    let now_ms = phases.server_time_ms().await.unwrap();
    let sandboxes = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let deadline = sandboxes
        .update_one(
            doc! {"_id": reviving.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {"op_lease.deadline_at_ms": now_ms - 1}},
        )
        .await
        .unwrap();
    assert_eq!(deadline.modified_count, 1);
    let operation = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        phases
            .mark_fencing_rollback(&operation, Some(RollbackCause::Deadline))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::Deadline)
    );
    let rollback = peer
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let current = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
    let (mut starting, startup) = store
        .seed_retained_starting_agent_fixture(&current, &at)
        .await;
    starting.hydrate_operation_lease(Some(
        mongodb::bson::deserialize_from_document(startup.clone()).unwrap(),
    ));
    let starting_rows = client.database(&database).collection::<Document>("agents");
    let starting_filter = doc! {"_id": starting.id.as_str()};
    starting_rows
        .update_one(
            starting_filter.clone(),
            doc! {"$set": {"record.conversation.active_turn": 1_i64}},
        )
        .await
        .unwrap();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    WakeTimeoutFixture {
        client,
        database,
        store,
        custody,
        peer,
        at,
        followup_image,
        reviving,
        agents,
        command,
        mint,
        debts,
        debt_filter,
        adapter,
        source,
        permit,
        rollback,
        current,
        starting,
        startup,
        starting_rows,
        starting_filter,
        worker,
    }
}

async fn publish_wake_timeout_rollback(fixture: WakeTimeoutFixture) {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause};
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
    use layer3_adapter::owner_protocol::ReceiverPauseLookup;
    use mongodb::bson::doc;
    let WakeTimeoutFixture {
        client,
        database,
        store,
        custody,
        peer,
        at,
        followup_image,
        reviving,
        agents,
        command,
        mint,
        debts,
        debt_filter,
        adapter,
        source,
        permit,
        rollback,
        current,
        starting,
        startup,
        starting_rows,
        starting_filter,
        worker,
    } = fixture;
    let agent = &agents[0];
    let command_id = &command.receipt.envelope.command_id;
    let publish = || {
        rollback_publication(
            &store,
            &custody,
            &worker,
            &rollback,
            &current,
            RollbackCause::Deadline,
            &at,
        )
    };
    let mut publication = publish();
    tokio::time::timeout(Duration::from_secs(4), async {
        tokio::select! {
            () = adapter.checking_absence.notified() => {}
            result = &mut publication => panic!("rollback published ahead of provider proof: {result:?}"),
        }
        assert_eq!(*adapter.fenced_permit.lock().unwrap(), Some(permit));
        let absence_request = adapter.absence_request.lock().unwrap().clone().unwrap();
        assert_eq!(absence_request.handle, source.handle);
        assert_eq!(absence_request.generation, source.generation);
        assert_eq!(
            absence_request.spec.home_volume.as_ref().unwrap().identity().unwrap(),
            reviving.retained_home_recovery().unwrap().home_identity,
        );
        let waiting = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(waiting.status, SandboxStatus::Reviving);
        assert!(peer
            .committed_receiver_stop(reviving.id.as_str(), &source.handle, source.generation)
            .await
            .unwrap()
            .paused_generation
            .is_none());
        assert_eq!(waiting.pending_followup_update(), Some(followup_image.as_str()));
        assert_eq!(peer.get_command(command_id).await.unwrap().as_ref(), Some(&command));
        assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());
        adapter.compute_absent.notify_one();
        assert!(matches!(publication.await, Err(SandboxStoreError::Conflict)));
    })
    .await
    .expect("provider proof must arrive within the admitted lease");

    assert_eq!(
        peer.get_sandbox(&reviving.id).await.unwrap().as_ref(),
        Some(&current)
    );
    assert_eq!(
        peer.get_command(command_id).await.unwrap().as_ref(),
        Some(&command)
    );
    assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());
    starting_rows
        .update_one(
            starting_filter.clone(),
            doc! {
                "$unset": {"record.conversation.active_turn": ""},
                "$set": {"record.conversation.turn_timeout": {"version": 1_i64}},
            },
        )
        .await
        .unwrap();
    adapter.compute_absent.notify_one();
    assert!(matches!(publish().await, Err(SandboxStoreError::Conflict)));
    assert_eq!(
        peer.get_sandbox(&reviving.id).await.unwrap().as_ref(),
        Some(&current)
    );
    assert_eq!(
        peer.get_command(command_id).await.unwrap().as_ref(),
        Some(&command)
    );
    assert!(debts.find_one(debt_filter.clone()).await.unwrap().is_none());

    starting_rows
        .update_one(
            starting_filter.clone(),
            doc! {
                "$unset": {"record.conversation.turn_timeout": ""},
            },
        )
        .await
        .unwrap();
    adapter.compute_absent.notify_one();
    assert_eq!(publish().await.unwrap(), Confirmed::Applied(()));
    let waiting_agent = starting_rows
        .find_one(starting_filter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(waiting_agent.get_document("op_lease").unwrap(), &startup);
    assert_eq!(peer.get_agent(&starting.id).await.unwrap(), Some(starting));

    let paused = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert!(paused.pending_followup_update().is_none());
    assert_eq!(
        paused.retained_runtime_binding(),
        reviving.retained_runtime_binding()
    );
    assert_eq!(paused.lifecycle.home, reviving.lifecycle.home);
    for (captured, expected) in [
        (source.generation, Some(source.generation)),
        (0, None),
        (source.generation + 1, None),
    ] {
        let stop = peer
            .committed_receiver_stop(paused.id.as_str(), &source.handle, captured)
            .await
            .unwrap();
        assert_eq!(stop.paused_generation, expected);
        assert!(stop.replacement.is_none());
        assert!(!stop.retired);
    }
    assert_eq!(paused.credential.key_generation, mint.generation);
    assert_eq!(paused.credential.current, reviving.credential.current);
    let debt = debts.find_one(debt_filter).await.unwrap().unwrap();
    assert_eq!(debt.get_str("status").unwrap(), "pending");
    let targets = debt
        .get_document("payload")
        .unwrap()
        .get_array("targets")
        .unwrap();
    let [mongodb::bson::Bson::Document(target)] = targets.as_slice() else {
        panic!("expected the original mint as the sole compensation target");
    };
    assert_eq!(target.get_str("kind").unwrap(), "mint");
    assert_eq!(target.get_str("mint_op_id").unwrap(), mint.operation_id);
    assert_eq!(target.get_str("provider_identity").unwrap(), "a".repeat(64));
    assert_eq!(target.get_str("request_digest").unwrap(), "b".repeat(64));
    let persisted = peer.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(persisted.status, AgentStatus::Paused);
    assert_eq!(persisted.conversation, agent.conversation);
    let failed = peer.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(failed.receipt, command.receipt);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(failed.revision, command.revision + 1);
    assert_eq!(
        failed.work.failure.unwrap().code,
        CommandFailureCode::SandboxReviveTimeout
    );
    client.database(&database).drop().await.unwrap();
}
