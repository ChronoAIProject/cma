use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::store::agent_commands::binding::REVIVE_TRIGGER_COMMAND;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
};

enum Interruption {
    Stop,
    Delete,
}

enum SupersedingAction {
    Interrupt(Interruption),
    Cancel,
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn starting_agent_revive_rollback_fails_exact_trigger() {
    crate::dependency_test_support::on_test_stack(|| exercise(false, None));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn starting_agent_revive_success_returns_exact_trigger_to_queue() {
    crate::dependency_test_support::on_test_stack(|| exercise(true, None));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn starting_agent_revive_success_after_stop_preserves_interrupted_trigger() {
    crate::dependency_test_support::on_test_stack(|| {
        exercise(true, Some(SupersedingAction::Interrupt(Interruption::Stop)))
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn starting_agent_revive_rollback_after_delete_preserves_interrupted_trigger() {
    crate::dependency_test_support::on_test_stack(|| {
        exercise(
            false,
            Some(SupersedingAction::Interrupt(Interruption::Delete)),
        )
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn starting_agent_revive_rollback_after_queued_cancellation_preserves_trigger() {
    crate::dependency_test_support::on_test_stack(|| {
        exercise(false, Some(SupersedingAction::Cancel))
    });
}

async fn exercise(succeeds: bool, action: Option<SupersedingAction>) {
    let (client, name) = database("command_revival_starting").await;
    let mut fixture = Fixture::with_budget(&client, &name, true).await;
    let unrelated_id = fixture.command.receipt.envelope.command_id.clone();
    let store = &fixture.store;
    let unrelated_filter = doc! {"_id": unrelated_id.as_str()};
    let mut unrelated = store
        .agent_commands
        .find_one(unrelated_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unrelated.get_str("status").unwrap(), "queued");
    let unrelated_hold = doc! {"_id": format!("command:{unrelated_id}")};
    let mut held = store
        .model_budget
        .find_one(unrelated_hold.clone())
        .await
        .unwrap();
    assert!(held.is_some());

    // Explicit Pause can preserve a Starting child and its independent lease.
    let mut starting = fixture.agent.clone();
    starting.status = AgentStatus::Starting;
    starting.conversation.conversation_id = None;
    starting.conversation.runtime_generation = None;
    starting.ready_at = None;
    let millis = store
        .sandbox_phases("paused")
        .server_time_ms()
        .await
        .unwrap();
    let startup = ActiveOpLease::successor(
        None,
        "fixture-starting-agent".into(),
        MajorOpKind::StartAgent,
        "fixture-member".into(),
        millis,
    )
    .unwrap();
    let startup_document = mongodb::bson::serialize_to_document(&startup).unwrap();
    starting.hydrate_operation_lease(Some(startup));
    let mut starting_document = crate::store::agents::agent_document(&starting).unwrap();
    starting_document.insert("op_lease", startup_document);
    let result = store
        .agents
        .replace_one(doc! {"_id": starting.id.as_str()}, starting_document)
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    let result = store
        .budget_settings
        .update_one(
            doc! {"_id": "platform"},
            doc! {"$set": {"settings.model_budget.owners.0.policy.owner_day_limit": 1_000_i64}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);

    let request =
        shared_message_reservation(store, &starting, &fixture.parent, "starts-revive").await;
    fixture.command = record(store.reserve_command(request).await.unwrap());
    let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
    let SandboxLifecycleCommandResult::Accepted(result) =
        store.schedule_command_revival(proof).await.unwrap()
    else {
        panic!("a Starting Agent's ordinary message must admit Revive");
    };
    assert_eq!(
        result.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    let reviving = store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let (parent, command, _) = fixture.documents().await;
    let id = &fixture.command.receipt.envelope.command_id;
    assert_eq!(
        parent.unwrap().get_str(REVIVE_TRIGGER_COMMAND).unwrap(),
        id.as_str()
    );
    assert_eq!(command.unwrap().get_str("status").unwrap(), "admitted");
    let mut parked = fixture.command.clone();
    parked.revision += 1;
    assert_eq!(store.get_command(id).await.unwrap(), Some(parked.clone()));

    let expected_agent = if let Some(SupersedingAction::Interrupt(control)) = action {
        let current = interrupt_trigger(store, &starting, control).await;
        let (_, interrupted, _) = fixture.documents().await;
        let interrupted = interrupted.unwrap();
        assert_eq!(interrupted.get_str("status").unwrap(), "interrupted");
        assert_eq!(
            interrupted
                .get_document("interruption")
                .unwrap()
                .get_str("op_id")
                .unwrap(),
            current.operation_lease().unwrap().op_id
        );
        parked.revision += 1;
        parked.status = AgentResponseStatus::Cancelled;
        assert_eq!(store.get_command(id).await.unwrap(), Some(parked.clone()));
        unrelated = store
            .agent_commands
            .find_one(unrelated_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unrelated.get_str("status").unwrap(), "interrupted");
        held = store
            .model_budget
            .find_one(unrelated_hold.clone())
            .await
            .unwrap();
        current
    } else if matches!(action, Some(SupersedingAction::Cancel)) {
        parked = cancel_trigger(store, &starting, &reviving, &parked).await;
        assert_eq!(store.get_command(id).await.unwrap(), Some(parked.clone()));
        starting
    } else {
        starting
    };
    if succeeds {
        assert_success(&fixture, &reviving, &expected_agent, parked).await;
    } else {
        rollback::assert_trigger_rollback(&fixture, &reviving, &parked).await;
    }
    let observed_agent = store.get_agent(&expected_agent.id).await.unwrap().unwrap();
    assert_eq!(observed_agent.status, expected_agent.status);
    assert_eq!(
        observed_agent.operation_lease(),
        expected_agent.operation_lease()
    );
    let (parent, _, _) = fixture.documents().await;
    assert!(!parent.unwrap().contains_key(REVIVE_TRIGGER_COMMAND));
    assert_eq!(
        store
            .agent_commands
            .find_one(unrelated_filter)
            .await
            .unwrap(),
        Some(unrelated)
    );
    assert_eq!(
        store.model_budget.find_one(unrelated_hold).await.unwrap(),
        held
    );
    client.database(&name).drop().await.unwrap();
}

async fn cancel_trigger(
    store: &MongoSandboxStore,
    starting: &Agent,
    parent: &Sandbox,
    parked: &AdmittedAgentCommand,
) -> AdmittedAgentCommand {
    let mut command = shared_message_reservation(store, starting, parent, "cancel-revive").await;
    command.envelope.command = AgentCommand::Interrupt;
    command.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    command.response_id = None;
    let request = QueuedCancellationReservation {
        command,
        target: QueuedCancellationTarget {
            response_id: parked.receipt.response_id.clone().unwrap(),
            source_command_id: parked.receipt.envelope.command_id.clone(),
            expected_command_revision: parked.revision,
        },
        observed_agent: starting.clone().into(),
    };
    let QueuedCancellationOutcome::Applied(result) =
        store.cancel_queued_response(request).await.unwrap()
    else {
        panic!("the parked response must remain cancellable");
    };
    assert_eq!(result.response.status, AgentResponseStatus::Cancelled);
    assert_eq!(result.response.revision, parked.revision + 1);
    result.response
}

async fn interrupt_trigger(
    store: &MongoSandboxStore,
    starting: &Agent,
    control: Interruption,
) -> Agent {
    let target = AgentControlTarget::from(starting);
    let requested_at = layer2_core::now_rfc3339();
    let (expected_status, result) = match control {
        Interruption::Stop => (
            AgentStatus::Stopping,
            store
                .schedule_agent_stop(AgentStopRequest {
                    target,
                    reason: AgentStopReason::Owner,
                    requested_at,
                })
                .await,
        ),
        Interruption::Delete => (
            AgentStatus::Deleting,
            store
                .schedule_agent_delete(AgentDeleteRequest {
                    target,
                    requested_at,
                })
                .await,
        ),
    };
    let AgentControlResult::Scheduled(agent) = result.unwrap() else {
        panic!("the first Agent control request must schedule the operation");
    };
    assert_eq!(agent.status, expected_status);
    agent
}

async fn assert_success(
    fixture: &Fixture,
    reviving: &Sandbox,
    starting: &Agent,
    mut parked: AdmittedAgentCommand,
) {
    let store = &fixture.store;
    let id = parked.receipt.envelope.command_id.clone();
    let hold = doc! {"_id": format!("command:{id}")};
    let reserved = store
        .model_budget
        .find_one(hold.clone())
        .await
        .unwrap()
        .unwrap();
    let interrupted = parked.status == AgentResponseStatus::Cancelled;
    assert_eq!(
        reserved
            .get_document("record")
            .unwrap()
            .get_document("reservation")
            .unwrap()
            .get_bool("settled")
            .unwrap(),
        interrupted
    );
    let (_, before, _) = fixture.documents().await;
    // Admission parks the command before a worker owns the Revive.
    let original = reviving.in_flight_operation().unwrap();
    let claimed = store.replace_reopen_fixture_owner(reviving, original).await;
    let reviving = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(reviving.in_flight_operation(), Some(&claimed));
    let ctx = store
        .read_admitted_sandbox_operation(
            &reviving.id,
            layer2_core::sandbox_shard_id(reviving.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_id, original.op_id);
    assert!(ctx.owner_epoch > 0);
    let active = store
        .publish_original_image_without_followup_fixture(&ctx, &reviving)
        .await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        store.model_budget.find_one(hold).await.unwrap(),
        Some(reserved)
    );
    let (_, command, _) = fixture.documents().await;
    if interrupted {
        assert_eq!(command, before);
        assert_eq!(store.get_command(&id).await.unwrap(), Some(parked));
        return;
    }
    parked.revision += 1;
    assert_eq!(store.get_command(&id).await.unwrap(), Some(parked.clone()));
    let command = command.unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert!(!command.contains_key("revive_operation"));

    let now = layer2_core::now_rfc3339();
    assert!(!command_ready_for_claim(&parked, Some(starting), &now));
    let mut ready = starting.clone();
    ready.status = AgentStatus::Ready;
    assert!(command_ready_for_claim(&parked, Some(&ready), &now));
}
