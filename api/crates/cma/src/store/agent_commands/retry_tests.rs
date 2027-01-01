use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::super::sandbox_mongo::{
    commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};
use super::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservationResult};

#[test]
fn response_lookup_failure_records_only_driver_class_and_code() {
    use crate::runtime_request_audit::tests::LogCapture;
    use mongodb::{bson::doc, error::ErrorKind};
    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(capture.clone())
        .finish();
    let error = mongodb::bson::deserialize_from_document(doc! {
        "code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "private-fixture-query",
    })
    .unwrap();
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(
            super::response_lookup_failure(ErrorKind::Command(error).into()),
            CommandLedgerError::Unavailable
        );
    });
    let log = capture.text();
    assert!(log.contains("reason=\"command\""));
    assert!(log.contains("driver_code=50"));
    assert!(!log.contains("private-fixture-query"));
}

pub(super) async fn exercise_replay_race() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use layer2_core::budget::OwnerBudget;
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::sandbox::agent_io::AgentCommand;
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::RuntimeCapabilities;
    use layer2_core::RuntimeCapability::{Conversation, Interrupt, Usage};
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_replay");
    let mut agent = ready_agent(&parent, "agt_command_replay");
    agent.capabilities = RuntimeCapabilities::new([Conversation, Usage, Interrupt]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    super::lane_records::configure_test_budget(&store, &agent.owner, 100).await;

    let stores = [
        store,
        MongoSandboxStore::open(&client, &name).await.unwrap(),
        MongoSandboxStore::open(&client, &name).await.unwrap(),
    ];
    let results = futures_util::future::join_all((0..20).map(|index| {
        stores[index % stores.len()].reserve_command(request(&agent, &parent, "same-key"))
    }))
    .await
    .into_iter()
    .collect::<Result<Vec<_>, _>>()
    .unwrap();
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, CommandReservationResult::Created(_)))
            .count(),
        1,
    );
    let original = record(results[0].clone());
    assert!(results.into_iter().all(|result| record(result) == original));

    let store = &stores[0];
    for status in [super::records::ADMITTED, super::records::PENDING_STARTUP] {
        store
            .agent_commands
            .update_one(
                doc! {"_id": original.receipt.envelope.command_id.as_str()},
                doc! {"$set": {"status": status, "record.status": status}},
            )
            .await
            .unwrap();
        let mut replay = request(&agent, &parent, "same-key");
        replay.queue_capacity = 1;
        assert_eq!(
            store.reserve_command(replay).await.unwrap(),
            CommandReservationResult::Existing(Box::new(original.clone())),
        );
        let mut newcomer = request(&agent, &parent, "full-queue");
        newcomer.queue_capacity = 1;
        assert_eq!(
            store.reserve_command(newcomer).await,
            Err(CommandLedgerError::QueueFull)
        );
    }

    let mut mismatch = request(&agent, &parent, "same-key");
    mismatch.envelope.command = AgentCommand::message("A different input.");
    mismatch.envelope.request_fingerprint = mismatch.envelope.command.fingerprint().unwrap();
    assert_eq!(
        store.reserve_command(mismatch).await,
        Err(CommandLedgerError::IdempotencyConflict),
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        1
    );
    assert_eq!(
        store.model_budget.count_documents(doc! {}).await.unwrap(),
        2
    );
    let owner = store
        .model_budget
        .find_one(doc! {"_id": format!("owner:{}", agent.owner)})
        .await
        .unwrap()
        .unwrap();
    let budget: OwnerBudget =
        mongodb::bson::deserialize_from_document(owner.get_document("record").unwrap().clone())
            .unwrap();
    assert_eq!((budget.reserved, budget.spent), (100, 0));
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn exercise_sandbox_fenced_admission() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
    use cma_core_store::agent_command_store::AgentCommandStore as _;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStore as _;
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_fenced_command");
    let agent = ready_agent(&parent, "agt_fenced_command");
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;

    let original = request(&agent, &parent, "original");
    let admitted = record(
        store
            .reserve_command_at_sandbox_fence(original.clone(), 0)
            .await
            .unwrap(),
    );
    let lease = ActiveOpLease::successor(
        None,
        "retained-revive".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        10,
    )
    .unwrap();
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&lease).unwrap(),
            doc! {},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: lease.op_fence
        },
    );
    let successor =
        super::lane_records::take_over_fixture_lease(&store, &mut tx, &parent.id, &lease).await;
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    assert_eq!(
        store
            .get_sandbox(&parent.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        parent.revision
    );

    let fresh = request(&agent, &parent, "fresh");
    for stale in [0, lease.op_fence] {
        assert_eq!(
            store
                .reserve_command_at_sandbox_fence(fresh.clone(), stale)
                .await,
            Err(CommandLedgerError::StaleClaim),
        );
    }
    assert_eq!(
        store
            .reserve_command_at_sandbox_fence(original, 0)
            .await
            .unwrap(),
        CommandReservationResult::Existing(Box::new(admitted)),
    );
    assert!(matches!(
        store
            .reserve_command_at_sandbox_fence(fresh, successor.op_fence)
            .await,
        Ok(CommandReservationResult::Created(_)),
    ));
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        2
    );
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn exercise_revive_release(timed_out: bool) {
    use super::binding::{CommandReviveOperation, PauseAdmission, ReviveSettlement};
    use super::lane_records::take_over_fixture_lease;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use cma_core_store::agent_command_store::AgentCommandStore as _;
    use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailure, CommandFailureCode};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::sandbox::{AgentStatus, SandboxHomeRecovery, SandboxStatus};
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_revive_contract");
    let mut agent = ready_agent(&parent, "agt_command_revive_contract");
    if timed_out {
        use layer2_core::RuntimeCapability::{Conversation, Interrupt, Usage};
        agent.capabilities =
            layer2_core::RuntimeCapabilities::new([Conversation, Interrupt, Usage]);
        super::lane_records::configure_test_budget(&store, &agent.owner, 1000).await;
    }
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    let other = ready_agent(&parent, "agt_revive_other");
    insert_agent(&store, &other, &other.updated_at).await;
    let unrelated = record(
        store
            .reserve_command(request(&agent, &parent, "already-queued"))
            .await
            .unwrap(),
    );
    let mut pending = Vec::new();
    for key in ["first", "second"] {
        let mut wake = request(&agent, &parent, key);
        wake.queue_capacity = 8;
        pending.push(record(store.reserve_command(wake).await.unwrap()));
    }
    let pause = ActiveOpLease::successor(
        None,
        "previous-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let operation = |op_id, op_fence| CommandReviveOperation {
        sandbox_id: &parent.id,
        op_id,
        op_fence,
    };
    let mut paused_parent = parent.clone();
    paused_parent.status = SandboxStatus::Paused;
    paused_parent.runtime = None;
    let home =
        crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home(&parent.id);
    paused_parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: home.attachment().unwrap().identity().unwrap(),
        source_generation: parent.lifecycle.runtime_generation_high_water,
        resume_pause: None,
    }));
    paused_parent.lifecycle.home = Some(Box::new(home));
    let pausing = sandbox_in_operation(&parent, SandboxStatus::Pausing, &pause);
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&pause).unwrap(),
            doc! {"$set": fixture_sandbox_fields(&pausing)},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: pause.op_fence
        },
    );
    let mut wake = request(&agent, &pausing, "wake-after-pause");
    wake.queue_capacity = 8;
    let wake_command = record(super::reserve::apply(&store, &wake, &mut tx).await.unwrap());
    let pause_successor = take_over_fixture_lease(&store, &mut tx, &parent.id, &pause).await;
    let lease = ActiveOpLease::successor(
        Some(&pause_successor),
        "revive-receipt".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        10,
    )
    .unwrap();
    let reviving = sandbox_in_operation(&paused_parent, SandboxStatus::Reviving, &lease);
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&lease).unwrap(),
            doc! {"$set": fixture_sandbox_fields(&reviving)},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: lease.op_fence
        },
    );
    let original = &pending[0];
    let id = original.receipt.envelope.command_id.as_str();
    let hold_key = format!("command:{id}");
    let original_hold = store
        .model_budget
        .find_one(doc! {"_id": &hold_key})
        .session(&mut tx)
        .await
        .unwrap();
    use mongodb::bson::Bson;
    let malformed_authority = [
        (
            &store.sandboxes,
            parent.id.as_str(),
            "op_lease.op_id",
            Bson::from(vec![lease.op_id.as_str(), "different-revive"]),
            CommandLedgerError::StaleClaim,
            lease.op_id.as_str(),
        ),
        (
            &store.sandboxes,
            parent.id.as_str(),
            "op_lease.op_kind",
            Bson::from(vec!["revive_sandbox", "pause_sandbox"]),
            CommandLedgerError::StaleClaim,
            lease.op_id.as_str(),
        ),
        (
            &store.agents,
            agent.id.as_str(),
            "sandbox_id",
            Bson::from(vec![parent.id.as_str(), "sbx_other"]),
            CommandLedgerError::NotFound,
            lease.op_id.as_str(),
        ),
        (
            &store.sandboxes,
            parent.id.as_str(),
            "record.status",
            Bson::from("failed"),
            CommandLedgerError::Corrupt,
            lease.op_id.as_str(),
        ),
        (
            &store.agents,
            agent.id.as_str(),
            "record.sandbox_id",
            Bson::from("sbx_other"),
            CommandLedgerError::Corrupt,
            lease.op_id.as_str(),
        ),
        (
            &store.agents,
            agent.id.as_str(),
            "record.status",
            Bson::from("starting"),
            CommandLedgerError::Corrupt,
            lease.op_id.as_str(),
        ),
        (
            &store.sandboxes,
            parent.id.as_str(),
            "op_lease.op_id",
            Bson::from(""),
            CommandLedgerError::StaleClaim,
            "",
        ),
    ];
    let elected = fixture_row(&store.agent_commands, &mut tx, id).await;
    for (collection, target, field, value, expected, op_id) in &malformed_authority {
        let (original_row, malformed) =
            alter_authority(collection, &mut tx, target, field, value.clone()).await;
        assert!(
            matches!(
                store.park_for_revive(
                    &mut tx, operation(op_id, lease.op_fence), original.clone(), None,
                ).await,
                Err(ApplyError::Domain(ref error)) if error == expected
            ),
            "{field}"
        );
        restore_fixture_row(collection, &mut tx, target, original_row, malformed).await;
    }
    assert_eq!(
        fixture_row(&store.agent_commands, &mut tx, id).await,
        elected
    );
    let mut changed = original.clone();
    changed.receipt.envelope.command =
        layer2_core::sandbox::agent_io::AgentCommand::message("Changed retained input");
    changed.receipt.envelope.request_fingerprint =
        changed.receipt.envelope.command.fingerprint().unwrap();
    let mut foreign = original.clone();
    foreign.receipt.envelope.agent_id = other.id.clone();
    for forged in [changed, foreign] {
        assert!(matches!(
            store
                .park_for_revive(
                    &mut tx,
                    operation(&lease.op_id, lease.op_fence),
                    forged,
                    None
                )
                .await,
            Err(ApplyError::Domain(CommandLedgerError::Conflict)),
        ));
    }
    let stored = store
        .agent_commands
        .find_one(doc! {"_id": id})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&super::records::read(&stored).unwrap(), original);
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .session(&mut tx)
            .await
            .unwrap(),
        original_hold,
    );
    for command in &pending {
        store
            .park_for_revive(
                &mut tx,
                operation(&lease.op_id, lease.op_fence),
                command.clone(),
                None,
            )
            .await
            .unwrap();
    }
    let wake_id = wake_command.receipt.envelope.command_id.as_str();
    let after_pause = || {
        Some(PauseAdmission {
            sandbox_id: &parent.id,
            lease: &pause_successor,
        })
    };
    let wake_before = fixture_row(&store.agent_commands, &mut tx, wake_id).await;
    let wake_hold_key = doc! {"_id": format!("command:{wake_id}")};
    let wake_hold = store
        .model_budget
        .find_one(wake_hold_key.clone())
        .session(&mut tx)
        .await
        .unwrap();
    for (field, value) in malformed_pause_fields(&pause_successor) {
        let forged = pause_lease_with(&pause_successor, field, value);
        assert!(
            matches!(
                store
                    .park_for_revive(
                        &mut tx,
                        operation(&lease.op_id, lease.op_fence),
                        wake_command.clone(),
                        Some(PauseAdmission {
                            sandbox_id: &parent.id,
                            lease: &forged
                        }),
                    )
                    .await,
                Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
            ),
            "{field}"
        );
    }
    assert_eq!(
        fixture_row(&store.agent_commands, &mut tx, wake_id).await,
        wake_before
    );
    assert_eq!(
        store
            .model_budget
            .find_one(wake_hold_key)
            .session(&mut tx)
            .await
            .unwrap(),
        wake_hold
    );
    let (wake_row, malformed_wake) =
        array_marker(&store, &mut tx, wake_id, "wake_after_pause").await;
    assert!(matches!(
        store
            .park_for_revive(
                &mut tx,
                operation(&lease.op_id, lease.op_fence),
                wake_command.clone(),
                after_pause()
            )
            .await,
        Err(ApplyError::Domain(CommandLedgerError::Conflict)),
    ));
    restore_fixture_row(
        &store.agent_commands,
        &mut tx,
        wake_id,
        wake_row,
        malformed_wake,
    )
    .await;
    store
        .park_for_revive(
            &mut tx,
            operation(&lease.op_id, lease.op_fence),
            wake_command.clone(),
            after_pause(),
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let mut empty = request(&agent, &reviving, "empty-revive-id");
    empty.queue_capacity = 8;
    start_transaction(&mut tx).await.unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"op_lease.op_id": ""}},
        )
        .session(&mut tx)
        .await
        .unwrap();
    assert!(matches!(
        super::reserve::apply(&store, &empty, &mut tx).await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    tx.abort_guarded().await.unwrap();
    assert!(store
        .agent_commands
        .find_one(doc! {"_id": empty.envelope.command_id.as_str()},)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .model_budget
        .find_one(doc! {"_id": format!("command:{}", empty.envelope.command_id)},)
        .await
        .unwrap()
        .is_none());
    let mut join = request(&agent, &reviving, "joins-revive");
    join.queue_capacity = 8;
    let joined = record(store.reserve_command(join).await.unwrap());
    assert_eq!(
        store
            .agent_commands
            .count_documents(doc! {"status": super::records::ADMITTED})
            .await
            .unwrap(),
        4,
    );

    start_transaction(&mut tx).await.unwrap();
    let successor = take_over_fixture_lease(&store, &mut tx, &parent.id, &lease).await;
    let failure = timed_out.then(|| CommandFailure {
        code: CommandFailureCode::SandboxReviveTimeout,
        at: agent.updated_at.clone(),
    });
    let outcome = || match &failure {
        Some(failure) => ReviveSettlement::Failed(failure.clone()),
        None => ReviveSettlement::Runnable,
    };
    let final_parent = if timed_out { &paused_parent } else { &parent };
    let final_status = if timed_out {
        SandboxStatus::Paused
    } else {
        SandboxStatus::Active
    };
    assert_eq!(
        transition_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            successor.op_fence,
            SandboxStatus::Reviving.as_str(),
            doc! {"$set": fixture_sandbox_fields(final_parent)},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    if timed_out {
        let mut paused = agent.clone();
        paused
            .transition(AgentStatus::Paused, agent.updated_at.clone(), None)
            .unwrap();
        let fields = crate::store::agents::agent_replacement_fields(&paused).unwrap();
        let updated = store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
    }
    for rejected in [
        operation("other-revive", successor.op_fence),
        operation(&lease.op_id, lease.op_fence),
    ] {
        assert!(matches!(
            store
                .settle_revive(&mut tx, rejected, &agent.id, final_status, outcome(),)
                .await,
            Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
        ));
    }
    let elected = fixture_row(&store.agent_commands, &mut tx, id).await;
    for (collection, target, field, value, expected, op_id) in &malformed_authority {
        let (original_row, malformed) =
            alter_authority(collection, &mut tx, target, field, value.clone()).await;
        assert!(
            matches!(
                store.settle_revive(
                    &mut tx, operation(op_id, successor.op_fence), &agent.id, final_status, outcome(),
                ).await,
                Err(ApplyError::Domain(ref error)) if error == expected
            ),
            "{field}"
        );
        restore_fixture_row(collection, &mut tx, target, original_row, malformed).await;
    }
    assert_eq!(
        fixture_row(&store.agent_commands, &mut tx, id).await,
        elected
    );
    let (revive_row, malformed_revive) =
        array_marker(&store, &mut tx, id, "revive_operation").await;
    assert!(matches!(
        store
            .settle_revive(
                &mut tx,
                operation(&lease.op_id, successor.op_fence),
                &agent.id,
                final_status,
                outcome(),
            )
            .await,
        Err(ApplyError::Domain(CommandLedgerError::Corrupt)),
    ));
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .session(&mut tx)
            .await
            .unwrap(),
        original_hold,
    );
    restore_fixture_row(
        &store.agent_commands,
        &mut tx,
        id,
        revive_row,
        malformed_revive,
    )
    .await;
    let origin = i32::try_from(lease.op_fence).unwrap();
    for (expected, encoded_origin) in [
        (4, Bson::Int32(origin)),
        (0, Bson::Int64(i64::from(origin))),
    ] {
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"op_lease.admitted_fence": encoded_origin}},
            )
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(
            store
                .settle_revive(
                    &mut tx,
                    operation(&lease.op_id, successor.op_fence),
                    &agent.id,
                    final_status,
                    outcome(),
                )
                .await
                .unwrap(),
            expected,
        );
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let expected_status = if timed_out {
        AgentResponseStatus::Failed
    } else {
        AgentResponseStatus::Queued
    };
    for (command, revision_increment) in pending
        .into_iter()
        .map(|command| (command, 2))
        .chain([(joined, 1), (wake_command, 2)])
    {
        let observed = store
            .get_command(&command.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.receipt, command.receipt);
        assert_eq!(observed.revision, command.revision + revision_increment);
        assert_eq!(observed.status, expected_status);
        assert_eq!(observed.work.failure, failure);
    }
    assert_eq!(
        store
            .get_command(&unrelated.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(unrelated),
    );
    if timed_out {
        let owner = store
            .model_budget
            .find_one(doc! {"_id": format!("owner:{}", agent.owner)})
            .await
            .unwrap()
            .unwrap();
        let budget: layer2_core::budget::OwnerBudget =
            mongodb::bson::deserialize_from_document(owner.get_document("record").unwrap().clone())
                .unwrap();
        assert_eq!((budget.reserved, budget.spent), (100, 0));
    }
    client.database(&name).drop().await.unwrap();
}

fn fixture_sandbox_fields(sandbox: &layer2_core::sandbox::Sandbox) -> mongodb::bson::Document {
    sandbox.validate().unwrap();
    let mut fields = crate::store::sandboxes::sandbox_document(sandbox, 1).unwrap();
    fields.remove("_id");
    fields
}

fn sandbox_in_operation(
    sandbox: &layer2_core::sandbox::Sandbox,
    status: layer2_core::sandbox::SandboxStatus,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> layer2_core::sandbox::Sandbox {
    let mut sandbox = sandbox.clone();
    sandbox
        .transition(status, sandbox.updated_at.clone(), None)
        .unwrap();
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    sandbox
}

async fn array_marker(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    id: &str,
    field: &str,
) -> (mongodb::bson::Document, mongodb::bson::Document) {
    use mongodb::bson::doc;
    let target = doc! {"_id": id};
    let original = store
        .agent_commands
        .find_one(target.clone())
        .session(&mut *tx)
        .await
        .unwrap()
        .unwrap();
    let marker = original.get_document(field).unwrap().clone();
    let mut malformed = original.clone();
    malformed.insert(field, vec![marker, doc! {"unrelated": true}]);
    store
        .agent_commands
        .replace_one(target, malformed.clone())
        .session(tx)
        .await
        .unwrap();
    (original, malformed)
}

async fn fixture_row(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    tx: &mut mongodb::ClientSession,
    id: &str,
) -> mongodb::bson::Document {
    use mongodb::bson::doc;
    collection
        .find_one(doc! {"_id": id})
        .session(tx)
        .await
        .unwrap()
        .unwrap()
}

async fn alter_authority(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    tx: &mut mongodb::ClientSession,
    id: &str,
    field: &str,
    value: mongodb::bson::Bson,
) -> (mongodb::bson::Document, mongodb::bson::Document) {
    use mongodb::bson::doc;
    let original = collection
        .find_one_and_update(doc! {"_id": id}, doc! {"$set": {field: value}})
        .session(&mut *tx)
        .await
        .unwrap()
        .unwrap();
    (original, fixture_row(collection, tx, id).await)
}

async fn restore_fixture_row(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    tx: &mut mongodb::ClientSession,
    id: &str,
    restored: mongodb::bson::Document,
    expected_before: mongodb::bson::Document,
) {
    use mongodb::bson::doc;
    assert_eq!(
        collection
            .find_one_and_replace(doc! {"_id": id}, restored)
            .session(tx)
            .await
            .unwrap(),
        Some(expected_before),
    );
}

pub(super) async fn exercise_cancelled_pause_release() {
    use super::binding::PauseAdmission;
    use super::lane_records::{configure_test_budget, take_over_fixture_lease};
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::sandbox::SandboxStatus;
    use layer2_core::{RuntimeCapabilities, RuntimeCapability};
    use mongodb::bson::doc;

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_pause_release");
    let mut agent = ready_agent(&parent, "agt_pause_release");
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
        RuntimeCapability::Usage,
    ]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    configure_test_budget(&store, &agent.owner, 1000).await;
    let original = ActiveOpLease::successor(
        None,
        "cancelled-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let pausing = sandbox_in_operation(&parent, SandboxStatus::Pausing, &original);
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            mongodb::bson::serialize_to_document(&original).unwrap(),
            doc! {"$set": fixture_sandbox_fields(&pausing)},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: original.op_fence
        },
    );
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    for (field, value) in malformed_pause_fields(&original) {
        let mut refused = request(&agent, &pausing, "invalid-pause");
        refused.queue_capacity = 8;
        start_transaction(&mut tx).await.unwrap();
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {format!("op_lease.{field}"): value}},
            )
            .session(&mut tx)
            .await
            .unwrap();
        assert!(
            matches!(
                super::reserve::apply(&store, &refused, &mut tx).await,
                Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
            ),
            "{field}"
        );
        tx.abort_guarded().await.unwrap();
        assert!(store
            .agent_commands
            .find_one(doc! {"_id": refused.envelope.command_id.as_str()},)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .model_budget
            .find_one(doc! {"_id": format!("command:{}", refused.envelope.command_id)},)
            .await
            .unwrap()
            .is_none());
    }

    start_transaction(&mut tx).await.unwrap();
    let waking = record(
        super::reserve::apply(&store, &request(&agent, &pausing, "exact-pause"), &mut tx)
            .await
            .unwrap(),
    );
    let unrelated = record(
        super::reserve::apply(&store, &request(&agent, &pausing, "other-pause"), &mut tx)
            .await
            .unwrap(),
    );
    let other_id = unrelated.receipt.envelope.command_id.as_str();
    store
        .agent_commands
        .update_one(
            doc! {"_id": other_id},
            doc! {"$set": {"wake_after_pause.admission_key": "other-pause-admission"}},
        )
        .session(&mut tx)
        .await
        .unwrap();
    let key = format!("command:{}", waking.receipt.envelope.command_id);
    let hold = store
        .model_budget
        .find_one(doc! {"_id": &key})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    let mut successor = take_over_fixture_lease(&store, &mut tx, &parent.id, &original).await;
    successor.phase = OpExecPhase::FencingRollback;
    let mut active = fixture_sandbox_fields(&parent);
    active.insert("op_lease.phase", "fencing_rollback");
    assert_eq!(
        transition_with_fence(
            &store.sandboxes,
            &mut tx,
            parent.id.as_str(),
            successor.op_fence,
            "pausing",
            doc! {"$set": active},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    let admission = |lease| PauseAdmission {
        sandbox_id: &parent.id,
        lease,
    };
    assert!(matches!(
        store
            .release_cancelled_pause(&mut tx, admission(&original))
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    let waking_id = waking.receipt.envelope.command_id.as_str();
    let unchanged = fixture_row(&store.agent_commands, &mut tx, waking_id).await;
    for (field, value) in malformed_pause_fields(&successor) {
        let forged = pause_lease_with(&successor, field, value);
        assert!(
            matches!(
                store
                    .release_cancelled_pause(
                        &mut tx,
                        PauseAdmission {
                            sandbox_id: &parent.id,
                            lease: &forged,
                        }
                    )
                    .await,
                Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
            ),
            "{field}"
        );
    }
    let (valid_parent, contradictory_parent) = alter_authority(
        &store.sandboxes,
        &mut tx,
        parent.id.as_str(),
        "record.status",
        "paused".into(),
    )
    .await;
    assert!(matches!(
        store
            .release_cancelled_pause(&mut tx, admission(&successor))
            .await,
        Err(ApplyError::Domain(CommandLedgerError::Corrupt)),
    ));
    assert_eq!(
        fixture_row(&store.agent_commands, &mut tx, waking_id).await,
        unchanged
    );
    assert_eq!(fixture_row(&store.model_budget, &mut tx, &key).await, hold);
    restore_fixture_row(
        &store.sandboxes,
        &mut tx,
        parent.id.as_str(),
        valid_parent,
        contradictory_parent,
    )
    .await;
    let (waking_row, malformed_waking) =
        array_marker(&store, &mut tx, waking_id, "wake_after_pause").await;
    assert!(matches!(
        store
            .release_cancelled_pause(&mut tx, admission(&successor))
            .await,
        Err(ApplyError::Domain(CommandLedgerError::Corrupt)),
    ));
    restore_fixture_row(
        &store.agent_commands,
        &mut tx,
        waking_id,
        waking_row.clone(),
        malformed_waking,
    )
    .await;
    let parent_query = doc! {"_id": parent.id.as_str()};
    store
        .sandboxes
        .update_one(
            parent_query.clone(),
            doc! {"$set": {"status": ["active", "pausing"]}},
        )
        .session(&mut tx)
        .await
        .unwrap();
    assert!(matches!(
        store
            .release_cancelled_pause(&mut tx, admission(&successor))
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    assert_eq!(
        store
            .agent_commands
            .find_one(doc! {"_id": waking_id})
            .session(&mut tx)
            .await
            .unwrap(),
        Some(waking_row),
    );
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &key})
            .session(&mut tx)
            .await
            .unwrap(),
        Some(hold.clone()),
    );
    store
        .sandboxes
        .update_one(parent_query, doc! {"$set": {"status": "active"}})
        .session(&mut tx)
        .await
        .unwrap();
    use mongodb::bson::Bson;
    let originating = i32::try_from(original.op_fence).unwrap();
    for (expected, encoded_fence) in [
        (1, Bson::Int32(originating)),
        (0, Bson::Int64(i64::from(originating))),
    ] {
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"op_lease.admitted_fence": encoded_fence}},
            )
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(
            store
                .release_cancelled_pause(&mut tx, admission(&successor))
                .await
                .unwrap(),
            expected,
        );
    }
    let released = store
        .agent_commands
        .find_one(doc! {"_id": waking.receipt.envelope.command_id.as_str()})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    let mut expected = waking;
    expected.revision += 1;
    assert_eq!(super::records::read(&released).unwrap(), expected);
    assert_eq!(released.get_str("status").unwrap(), "queued");
    assert!(!released.contains_key("wake_after_pause"));
    let still_parked = store
        .agent_commands
        .find_one(doc! {"_id": other_id})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(super::records::read(&still_parked).unwrap(), unrelated);
    assert_eq!(
        still_parked.get_str("status").unwrap(),
        super::records::ADMITTED
    );
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &key})
            .session(&mut tx)
            .await
            .unwrap(),
        Some(hold)
    );
    tx.abort_guarded().await.unwrap();
    client.database(&name).drop().await.unwrap();
}

fn malformed_pause_fields(
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> [(&'static str, mongodb::bson::Bson); 3] {
    use mongodb::bson::Bson;
    [
        ("op_id", Bson::from("")),
        ("admitted_fence", Bson::from(0_i64)),
        (
            "admitted_fence",
            Bson::from(i64::try_from(lease.op_fence + 1).unwrap()),
        ),
    ]
}

fn pause_lease_with(
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    field: &str,
    value: mongodb::bson::Bson,
) -> layer2_core::sandbox::lifecycle::ActiveOpLease {
    let mut stored = mongodb::bson::serialize_to_document(lease).unwrap();
    stored.insert(field, value);
    mongodb::bson::deserialize_from_document(stored).unwrap()
}
