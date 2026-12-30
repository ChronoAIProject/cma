use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::{doc, Bson};

pub(super) async fn exercise_startup_release() {
    use super::{lane_records_tests::configure_test_budget, records, ApplyError};
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::admission::AdmissionCause;
    use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode, CommandLedgerError};
    use layer2_core::sandbox::{store::SandboxStore as _, AgentStatus};
    use layer2_core::{RuntimeCapabilities, RuntimeCapability};

    let (client, name, store) = database().await;
    let parent = active_sandbox("sbx_command_startup");
    let mut agent = ready_agent(&parent, "agt_command_startup");
    agent.status = AgentStatus::Starting;
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
        RuntimeCapability::Usage,
    ]);
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, &agent.updated_at).await;
    configure_test_budget(&store, &agent.owner, 1000).await;
    let intent = request(&agent, &parent, "first-command");
    let first = ActiveOpLease::successor(
        None,
        "initial-startup".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        10,
    )
    .unwrap();
    let second = ActiveOpLease::successor(
        Some(&first),
        "other-startup".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        20,
    )
    .unwrap();
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            mongodb::bson::serialize_to_document(&first).unwrap(),
            doc! {},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: first.op_fence
        },
    );
    let command = record(
        store
            .reserve_startup(&mut tx, &intent, AdmissionCause::Fresh)
            .await
            .unwrap(),
    );
    let command_id = &command.receipt.envelope.command_id;
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));

    let identity = doc! {
        "op_id": &first.op_id,
        "admission_key": first.effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete").as_str(),
    };
    start_transaction(&mut tx).await.unwrap();
    let hold = format!("command:{command_id}");
    let failure = CommandFailure {
        code: CommandFailureCode::RuntimeUnavailable,
        at: agent.updated_at.clone(),
    };
    let mut failed_agent = agent.clone();
    failed_agent
        .transition(AgentStatus::Failed, failure.at.clone(), None)
        .unwrap();
    let mut fields = crate::store::agents::agent_replacement_fields(&failed_agent).unwrap();
    fields.insert(
        "startup_command",
        mongodb::bson::serialize_to_bson(&command.receipt).unwrap(),
    );
    fields.insert("startup_command_hold", &hold);
    assert_eq!(
        transition_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            first.op_fence,
            "starting",
            doc! {"$set": fields},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    assert!(matches!(
        store
            .settle_startup_failure(&mut tx, first.op_fence, &command.receipt, None, &failure)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    assert!(!store
        .startup_failure_matches(
            &mut tx,
            &identity,
            first.op_fence,
            &command.receipt,
            Some(&hold),
            &failure
        )
        .await
        .unwrap());
    for _ in 0..2 {
        store
            .settle_startup_failure(
                &mut tx,
                first.op_fence,
                &command.receipt,
                Some(&hold),
                &failure,
            )
            .await
            .unwrap();
    }
    let failed = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    let failed = records::read(&failed).unwrap();
    assert_eq!(failed.receipt, command.receipt);
    assert_eq!(failed.revision, command.revision + 1);
    assert_eq!(failed.work.failure.as_ref(), Some(&failure));
    let settled_hold = store
        .model_budget
        .find_one(doc! {"_id": &hold})
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert!(settled_hold
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap()
        .get_bool("settled")
        .unwrap());
    let command_key = command_id.as_str();
    let fence = i64::try_from(first.op_fence).unwrap();
    let expected_reservation = settled_hold.get_document("record").unwrap()["reservation"].clone();
    for (collection, key, field, changed, original) in [
        (
            &store.agents,
            agent.id.as_str(),
            "status",
            Bson::from(vec!["failed", "ready"]),
            Bson::from("failed"),
        ),
        (
            &store.agent_commands,
            command_key,
            "startup_operation",
            Bson::from(vec![identity.clone(), doc! {"op_id": "other-startup"}]),
            Bson::from(identity.clone()),
        ),
        (
            &store.agent_commands,
            command_key,
            "startup_failure_fence",
            Bson::from(vec![fence, fence + 1]),
            Bson::from(fence),
        ),
        (
            &store.agent_commands,
            command_key,
            "startup_failure_fence",
            Bson::Double(fence as f64),
            Bson::from(fence),
        ),
        (
            &store.model_budget,
            hold.as_str(),
            "record.reservation",
            Bson::from(doc! {"settled": true}),
            expected_reservation,
        ),
        (
            &store.model_budget,
            hold.as_str(),
            "record.turn_sequence",
            Bson::from(1_i64),
            Bson::Null,
        ),
        (
            &store.model_budget,
            hold.as_str(),
            "record.runtime_generation",
            Bson::from(1_i64),
            Bson::Null,
        ),
    ] {
        let target = doc! {"_id": key};
        let before = collection
            .find_one_and_update(target.clone(), doc! {"$set": {field: changed}})
            .return_document(mongodb::options::ReturnDocument::After)
            .session(&mut tx)
            .await
            .unwrap()
            .unwrap();
        assert!(
            !store
                .startup_failure_matches(
                    &mut tx,
                    &identity,
                    first.op_fence,
                    &command.receipt,
                    Some(&hold),
                    &failure
                )
                .await
                .unwrap(),
            "{field}"
        );
        assert!(
            matches!(
                store
                    .settle_startup_failure(
                        &mut tx,
                        first.op_fence,
                        &command.receipt,
                        Some(&hold),
                        &failure
                    )
                    .await,
                Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
            ),
            "{field}"
        );
        assert_eq!(
            collection
                .find_one_and_update(target, doc! {"$set": {field: original}})
                .session(&mut tx)
                .await
                .unwrap(),
            Some(before),
            "{field}",
        );
    }
    assert_eq!(
        transition_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            first.op_fence,
            "failed",
            doc! {"$unset": {"op_lease.op_id": "", "op_lease.op_kind": ""}},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    assert!(store
        .startup_failure_matches(
            &mut tx,
            &identity,
            first.op_fence,
            &command.receipt,
            Some(&hold),
            &failure
        )
        .await
        .unwrap());
    let wrong_operation = doc! {"op_id": "other-startup", "admission_key": "other-admission"};
    for (operation, fence, expected_hold) in [
        (&wrong_operation, first.op_fence, Some(hold.as_str())),
        (&identity, second.op_fence, Some(hold.as_str())),
        (&identity, first.op_fence, None),
    ] {
        assert!(!store
            .startup_failure_matches(
                &mut tx,
                operation,
                fence,
                &command.receipt,
                expected_hold,
                &failure
            )
            .await
            .unwrap());
    }
    tx.abort_guarded().await.unwrap();

    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            mongodb::bson::serialize_to_document(&second).unwrap(),
            doc! {"$set": {"status": "ready"}},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: second.op_fence
        },
    );
    assert!(matches!(
        store
            .reserve_startup(&mut tx, &intent, AdmissionCause::Fresh)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim))
    ));
    assert!(matches!(
        store
            .release_startup(&mut tx, &agent.id, command_id, second.op_fence)
            .await,
        Err(ApplyError::Domain(CommandLedgerError::StaleClaim)),
    ));
    tx.abort_guarded().await.unwrap();

    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        transition_with_fence(
            &store.agents,
            &mut tx,
            agent.id.as_str(),
            first.op_fence,
            "starting",
            doc! {"$set": {"status": "ready"}}
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    for _ in 0..2 {
        store
            .release_startup(&mut tx, &agent.id, command_id, first.op_fence)
            .await
            .unwrap();
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let row = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let released = records::read(&row).unwrap();
    assert_eq!(row.get_str("status").unwrap(), "queued");
    assert_eq!(released.revision, command.revision + 1);
    assert_eq!(released.receipt, command.receipt);
    client.database(&name).drop().await.unwrap();
}
