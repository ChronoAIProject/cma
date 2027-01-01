use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::super::super::work_tests::{claim_request, live_request, message_mutation};
use super::super::interrupting_message::{finish, pair};
use super::source::ControlPost;
use super::*;
use axum::http::StatusCode;

const ORIGINAL: &str = "Inspect this.";
const EDITED: &str = "Inspect the latest revision.";

#[path = "queued_send_now_deadline_tests.rs"]
mod deadlines;
#[path = "queued_send_now_race_tests.rs"]
mod races;

async fn enqueue(
    store: &MongoSandboxStore,
    agent: &Agent,
    key: &str,
    capacity: u16,
) -> AdmittedAgentCommand {
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut request = live_request(agent, &parent, key);
    request.queue_capacity = capacity;
    record(store.reserve_command(request).await.unwrap())
}

fn source_of(row: &AdmittedAgentCommand) -> QueuedCancellationTarget {
    QueuedCancellationTarget {
        source_command_id: row.receipt.envelope.command_id.clone(),
        response_id: row.receipt.response_id.clone().unwrap(),
        expected_command_revision: row.revision,
    }
}

fn send(
    control: &TargetedControlReservation,
    row: &AdmittedAgentCommand,
    text: &str,
) -> QueuedInterruptReservation {
    let mut control = control.clone();
    control.command.envelope.command_id = AgentCommandId::generate();
    let mut pair = pair(control);
    let envelope = &mut pair.message.envelope;
    let AgentCommand::Message { input, .. } = &mut envelope.command else {
        unreachable!()
    };
    *input = AgentInput::text(text);
    envelope.request_fingerprint = envelope.command.fingerprint().unwrap();
    QueuedInterruptReservation {
        pair,
        source: source_of(row),
    }
}

fn cancel(
    control: &TargetedControlReservation,
    agent: &Agent,
    row: &AdmittedAgentCommand,
) -> QueuedCancellationReservation {
    let mut command = control.command.clone();
    command.key_sha256 = command_key_digest("remove-or-edit").unwrap();
    command.envelope.command_id = AgentCommandId::generate();
    QueuedCancellationReservation {
        command,
        target: source_of(row),
        observed_agent: agent.clone().into(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn double_click_and_replay_consume_only_the_selected_identical_message() {
    let (client, name) = database("send_now_replay").await;
    let (store, agent, control, active) = composed(&name, &client).await;
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let first = enqueue(&store, &agent, "first", 8).await;
    let second = enqueue(&store, &agent, "second", 8).await;
    let mut request = send(&control, &second, ORIGINAL);
    let retry = send(&control, &second, ORIGINAL);
    let (left, right) = tokio::join!(
        store.reserve_queued_interrupt(request.clone()),
        peer.reserve_queued_interrupt(retry),
    );
    let admitted = left.unwrap();
    assert_eq!(right.unwrap(), admitted);
    assert_eq!(admitted.response.status, AgentResponseStatus::Cancelled);
    assert_eq!(admitted.response.receipt, second.receipt);
    assert_eq!(admitted.response.revision, second.revision + 1);
    assert_eq!(admitted.response.work, CommandWorkState::default());
    assert_eq!(admitted.pair.control.record.receipt.response_id, None);
    assert_eq!(
        admitted.pair.control.record.target_turn,
        agent.conversation.active_turn
    );
    assert_eq!(
        admitted.pair.control.binding.response_command_id,
        active.receipt.envelope.command_id
    );
    assert_eq!(admitted.pair.control.record.receipt.agent_order, 4);
    assert_eq!(admitted.pair.message.receipt.agent_order, 5);
    assert_ne!(
        admitted.pair.message.receipt.response_id,
        second.receipt.response_id
    );
    assert_eq!(admitted.binding.source, request.source);
    assert_eq!(
        peer.list_queued_inputs(&agent.id).await.unwrap(),
        vec![first.clone(), admitted.pair.message.clone()]
    );
    assert_eq!(
        peer.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        5
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    let before = snapshot(&store).await;
    assert_eq!(
        peer.reserve_queued_interrupt(send(&control, &first, ORIGINAL))
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        peer.reserve_interrupting_message(request.pair.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(snapshot(&store).await, before);

    let next = finish_and_start(&store, &agent, &active).await;
    request.pair.control.observed_agent_revision = next.revision;
    assert_eq!(
        peer.reserve_queued_interrupt(request).await.unwrap(),
        admitted
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(next));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn stale_turn_and_changed_source_revision_leave_the_queue_untouched() {
    let (client, name) = database("send_now_stale").await;
    let (store, agent, control, active) = composed(&name, &client).await;
    let source = enqueue(&store, &agent, "pending", 8).await;
    let request = send(&control, &source, ORIGINAL);
    let before = snapshot(&store).await;
    let mut stale = request.clone();
    stale.source.expected_command_revision += 1;
    assert_eq!(
        store.reserve_queued_interrupt(stale).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
    let mut mismatched = request.clone();
    mismatched.source.response_id = AgentResponseId::generate();
    assert_eq!(
        store
            .reserve_queued_interrupt(mismatched)
            .await
            .unwrap_err(),
        CommandLedgerError::NotFound
    );
    assert_eq!(snapshot(&store).await, before);
    let next = finish_and_start(&store, &agent, &active).await;
    let mut stale = request;
    stale.pair.control.observed_agent_revision = next.revision;
    stale.pair.control.command.expected_agent_revision = next.revision;
    stale.pair.message.expected_agent_revision = next.revision;
    let before = snapshot(&store).await;
    assert!(matches!(
        store.reserve_queued_interrupt(stale).await,
        Err(CommandLedgerError::NotAdmissible)
    ));
    assert_eq!(snapshot(&store).await, before);
    assert_eq!(
        store.list_queued_inputs(&agent.id).await.unwrap(),
        vec![source]
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn rejected_successor_rolls_back_consumption_control_order_and_audits() {
    let (client, name) = database("send_now_rollback").await;
    let (store, agent, control, _) = composed(&name, &client).await;
    let selected = enqueue(&store, &agent, "selected", 2).await;
    let mut request = send(&control, &selected, ORIGINAL);
    let before = snapshot(&store).await;
    request.pair.control.command.queue_capacity = 1;
    request.pair.message.queue_capacity = 1;
    assert_eq!(
        store
            .reserve_queued_interrupt(request.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::QueueFull
    );
    assert_eq!(snapshot(&store).await, before);
    // There is room for the successor only if consumption releases capacity first.
    request.pair.control.command.queue_capacity = 2;
    request.pair.message.queue_capacity = 2;
    client
        .database(&name)
        .run_command(doc! {
            "collMod": "agent_commands",
            "validator": {"_id": {"$ne": request.pair.message.envelope.command_id.as_str()}},
            "validationLevel": "strict", "validationAction": "error",
        })
        .await
        .unwrap();
    let rejected = store.reserve_queued_interrupt(request.clone()).await;
    client
        .database(&name)
        .run_command(doc! {"collMod": "agent_commands", "validator": {}})
        .await
        .unwrap();
    assert_eq!(rejected.unwrap_err(), CommandLedgerError::Unavailable);
    assert_eq!(snapshot(&store).await, before);
    let accepted = store.reserve_queued_interrupt(request).await.unwrap();
    assert_eq!(accepted.pair.control.record.receipt.agent_order, 3);
    assert_eq!(accepted.pair.message.receipt.agent_order, 4);
    assert_eq!(accepted.response.status, AgentResponseStatus::Cancelled);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_send_now_dispatches_the_saved_edit_once_ahead_of_older_messages() {
    let (client, name) = database("send_now_edited").await;
    let (store, agent, control, active) = composed(&name, &client).await;
    let store = Arc::new(store);
    let first = enqueue(&store, &agent, "earlier", 8).await;
    let selected = enqueue(&store, &agent, "chosen", 8).await;
    let edit = QueuedInputReservation {
        cancellation: cancel(&control, &agent, &selected),
        text: EDITED.into(),
    };
    let QueuedInputOutcome::Applied(edited) = store.edit_queued_input(edit).await.unwrap() else {
        panic!("edit should be admitted");
    };
    let before = snapshot(&store).await;
    for stale in [&selected, &edited.response] {
        assert_eq!(
            store
                .reserve_queued_interrupt(send(&control, stale, ORIGINAL))
                .await
                .unwrap_err(),
            CommandLedgerError::Conflict
        );
        assert_eq!(snapshot(&store).await, before);
    }
    let post = ControlPost::send_now(
        &store,
        &agent,
        &control.target,
        &source_of(&edited.response),
    )
    .await;
    let (status, _, accepted) = post.send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["object"], "cma.response.interruption");
    assert_eq!(
        accepted["target"]["response_id"],
        control.target.response_id.as_str()
    );
    assert_eq!(
        accepted["target"]["turn_sequence"],
        control.target.turn_sequence
    );
    let (status, _, replay) = post.send().await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay, accepted);
    let original = store
        .get_command(&selected.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original.status, AgentResponseStatus::Cancelled);
    assert_eq!(original.queued_input, edited.response.queued_input);
    assert!(store
        .claim_next_command(claim_request(
            &agent,
            "before-stop",
            &layer2_core::now_rfc3339()
        ))
        .await
        .unwrap()
        .is_none());

    let ready = finish(&store, &agent, &active).await;
    let replacement = store
        .claim_next_command(claim_request(
            &ready,
            "send-now",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        accepted["response"]["receipt"]["command_id"],
        replacement.receipt.envelope.command_id.as_str()
    );
    assert_eq!(
        accepted["response"]["receipt"]["response_id"],
        replacement.receipt.response_id.as_ref().unwrap().as_str()
    );
    assert_ne!(
        replacement.receipt.response_id,
        selected.receipt.response_id
    );
    assert_eq!(
        replacement.receipt.envelope.command,
        send(&control, &edited.response, EDITED)
            .pair
            .message
            .envelope
            .command
    );
    let claim = &replacement.work.lease.as_ref().unwrap().claim;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut mutation = message_mutation(&ready, &parent, claim);
    mutation
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .intent = layer2_core::sandbox::AgentOperationIntent::send_message(EDITED);
    mutation.agent_logs[2] = AgentLogKind::OwnerMessage {
        content: EDITED.into(),
    };
    store.commit_agent_conversation(mutation).await.unwrap();
    store
        .release_command_claim(claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    let dispatched = store
        .get_command(&replacement.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        dispatched.work.dispatch.as_ref().unwrap().turn_sequence > control.target.turn_sequence
    );
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let ready = finish(&store, &current, &dispatched).await;
    let remaining = store
        .claim_next_command(claim_request(
            &ready,
            "ordinary",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(remaining.receipt, first.receipt);
    store
        .reject_command(
            &remaining.work.lease.as_ref().unwrap().claim,
            CommandFailureCode::AuthorityRevoked,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    // The fixture ended the turn directly, without dispatching its Stop.
    let deferred_stop = store
        .claim_next_command(claim_request(
            &ready,
            "no-duplicate",
            &layer2_core::now_rfc3339(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        accepted["control"]["receipt"]["command_id"],
        deferred_stop.receipt.envelope.command_id.as_str()
    );
    assert_eq!(
        deferred_stop.receipt.envelope.command,
        AgentCommand::Interrupt
    );
    assert_eq!(
        deferred_stop.target_turn,
        Some(control.target.turn_sequence)
    );
    assert!(store
        .list_queued_inputs(&agent.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        store
            .get_command(&selected.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(original),
    );
    client.database(&name).drop().await.unwrap();
}
