use crate::sandbox::agent_io::AgentCommandPolicy as _;
use super::queued_cancellations_tests::claim_request;
use super::targeted_controls_tests::fixtures::fixture;
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::sandbox::agent_io::*;
use crate::sandbox::store::InMemorySandboxStore;
use crate::sandbox::Agent;

const SAVED: &str = "saved follow-up\nwith a second line";

impl InMemorySandboxStore {
    pub(in crate::sandbox) fn set_queued_command_times_for_test(
        &self,
        id: &AgentCommandId,
        admitted_at: String,
        queue_deadline: String,
    ) {
        let mut state = self.lock();
        let record = state.agent_commands.get_mut(id).unwrap();
        assert_eq!(record.status, AgentResponseStatus::Queued);
        assert_eq!(record.work, CommandWorkState::default());
        record.receipt.admitted_at = admitted_at;
        record.queue_deadline = queue_deadline;
        record.validate().unwrap();
    }
}

fn message_for(control: &CommandReservation, body: AgentCommand) -> CommandReservation {
    let mut message = control.clone();
    message.envelope.command_id = AgentCommandId::generate();
    message.envelope.request_fingerprint = body.fingerprint().unwrap();
    message.envelope.command = body;
    message.response_id = Some(AgentResponseId::generate());
    message
}

fn prioritized(text: &str) -> AgentCommand {
    AgentCommand::Message {
        input: AgentInput::text(text),
        order: AgentInputOrder::InterruptAfterTurn { turn_sequence: 2 },
        metadata: Default::default(),
    }
}

async fn prepared() -> (
    InMemorySandboxStore,
    Agent,
    QueuedInterruptReservation,
    AdmittedAgentCommand,
) {
    let (store, agent, mut control, active) = fixture().await;
    control.command.queue_deadline = "2030-09-05T00:05:00Z".into();
    let mut queued = message_for(&control.command, AgentCommand::message("original"));
    queued.key_sha256 = command_key_digest("queue").unwrap();
    let CommandReservationResult::Created(source) = store.reserve_command(queued).await.unwrap()
    else {
        panic!("expected a new queued command")
    };
    let input = QueuedInputReservation {
        text: SAVED.into(),
        cancellation: QueuedCancellationReservation {
            command: control.command.clone(),
            target: QueuedCancellationTarget {
                response_id: source.receipt.response_id.clone().unwrap(),
                source_command_id: source.receipt.envelope.command_id.clone(),
                expected_command_revision: source.revision,
            },
            observed_agent: agent.clone().into(),
        },
    };
    let mut target = input.cancellation.target.clone();
    let QueuedInputOutcome::Applied(edit) = store.edit_queued_input(input).await.unwrap() else {
        panic!("expected a successful edit")
    };
    target.expected_command_revision = edit.response.revision;
    control.revision_policy = ControlRevisionPolicy::PairedInterrupt;
    control.command.envelope.command_id = AgentCommandId::generate();
    control.command.key_sha256 = command_key_digest("send-now").unwrap();
    control.command.queue_capacity = 2;
    let message = message_for(&control.command, prioritized(SAVED));
    let request = QueuedInterruptReservation {
        pair: InterruptingMessageReservation { control, message },
        source: target,
    };
    (store, agent, request, active)
}

#[tokio::test]
async fn queued_interrupt_replaces_an_edited_source_with_one_prioritized_successor() {
    let (store, agent, request, active) = prepared().await;
    assert!(store.supports_queued_interrupt());
    let before = store.list_queued_inputs(&agent.id).await.unwrap();
    assert_eq!(before.len(), 1);
    let mut retry = request.clone();
    retry.pair.control.command.envelope.command_id = AgentCommandId::generate();
    retry.pair.message.envelope.command_id = AgentCommandId::generate();
    retry.pair.message.response_id = Some(AgentResponseId::generate());
    let (one, two) = tokio::join!(
        store.reserve_queued_interrupt(request.clone()),
        store.reserve_queued_interrupt(retry)
    );
    let result = one.unwrap();
    assert_eq!(result, two.unwrap());
    assert_eq!(result.response.receipt, before[0].receipt);
    assert_eq!(result.response.status, AgentResponseStatus::Cancelled);
    assert_eq!(result.response.revision, before[0].revision + 1);
    assert_eq!(
        result.pair.control.record.target_turn,
        agent.conversation.active_turn
    );
    assert_eq!(
        result.pair.control.record.receipt.envelope.command,
        AgentCommand::Interrupt
    );
    assert_eq!(
        result.pair.message.effective_command().unwrap(),
        prioritized(SAVED)
    );
    assert_eq!(result.pair.message.status, AgentResponseStatus::Queued);
    assert_eq!(result.pair.message.receipt.agent_order, 5);
    assert_eq!(result.pair.control.record.receipt.agent_order, 4);
    let state = store.lock();
    assert_eq!(state.domain.agents[&agent.id], agent);
    assert_eq!(
        state.agent_commands[&active.receipt.envelope.command_id],
        active
    );
    assert_eq!(state.agent_commands.len(), 5);
    assert_eq!(state.agent_command_keys.len(), 5);
    assert_eq!(state.targeted_controls.len(), 1);
    assert_eq!(state.queued_interrupts.len(), 1);
    assert_eq!(state.agent_command_orders[&agent.id].last_order, 5);
}

#[tokio::test]
async fn queued_interrupt_replays_after_the_turn_changes_under_current_authority() {
    let (store, agent, mut request, active) = prepared().await;
    let original = store
        .reserve_queued_interrupt(request.clone())
        .await
        .unwrap();
    {
        let mut state = store.lock();
        let current = state.domain.agents.get_mut(&agent.id).unwrap();
        current.revision += 1;
        current.conversation.active_turn = Some(40);
        let target = state
            .agent_commands
            .get_mut(&active.receipt.envelope.command_id)
            .unwrap();
        target.status = AgentResponseStatus::Completed;
        target.revision += 1;
    }
    request.pair.control.observed_agent_revision += 1;
    assert_eq!(
        store
            .reserve_queued_interrupt(request.clone())
            .await
            .unwrap(),
        original
    );
    for change in 0..4 {
        let mut altered = request.clone();
        match change {
            0 => altered.source.source_command_id = AgentCommandId::generate(),
            1 => altered.source.response_id = AgentResponseId::generate(),
            2 => altered.source.expected_command_revision += 1,
            _ => altered.pair.control.target.response_id = AgentResponseId::generate(),
        }
        assert_eq!(
            store.reserve_queued_interrupt(altered).await.unwrap_err(),
            CommandLedgerError::IdempotencyConflict
        );
    }
    let mut stale = request.clone();
    stale.pair.control.command.policy.policy_revision += 1;
    stale.pair.message.policy = stale.pair.control.command.policy.clone();
    assert_eq!(
        store.reserve_queued_interrupt(stale).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
    request.pair.message.authority_deadline = Some(tokio::time::Instant::now());
    assert_eq!(
        store.reserve_queued_interrupt(request).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
}

#[tokio::test]
async fn queued_interrupt_and_cancellation_consume_the_same_revision_only_once() {
    let (store, agent, request, _) = prepared().await;
    let mut command = request.pair.control.command.clone();
    command.key_sha256 = command_key_digest("cancel").unwrap();
    command.envelope.command_id = AgentCommandId::generate();
    let cancellation = QueuedCancellationReservation {
        command,
        observed_agent: agent.clone().into(),
        target: request.source.clone(),
    };
    let (sent, withdrawn) = tokio::join!(
        store.reserve_queued_interrupt(request.clone()),
        store.cancel_queued_response(cancellation)
    );
    assert!(matches!(
        (sent, withdrawn),
        (Ok(_), Ok(QueuedCancellationOutcome::NotAdmitted))
            | (
                Err(CommandLedgerError::Conflict),
                Ok(QueuedCancellationOutcome::Applied(_))
            )
    ));
    let state = store.lock();
    let consumed = &state.agent_commands[&request.source.source_command_id];
    assert_eq!(consumed.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        consumed.revision,
        request.source.expected_command_revision + 1
    );
    assert_eq!(
        state.queued_interrupts.len() + state.queued_cancellations.len(),
        1
    );
    assert_eq!(state.targeted_controls.len(), state.queued_interrupts.len());
}

#[tokio::test]
async fn queued_interrupt_refuses_stale_or_substituted_text_without_side_effects() {
    let (store, _, request, _) = prepared().await;
    let before = store.lock().clone();
    let mut stale = request.clone();
    stale.source.expected_command_revision -= 1;
    let mut changed = request.clone();
    changed.pair.message = message_for(&changed.pair.control.command, prioritized("original"));
    for refused in [stale, changed] {
        assert_eq!(
            store.reserve_queued_interrupt(refused).await.unwrap_err(),
            CommandLedgerError::Conflict
        );
    }
    let state = store.lock();
    assert_eq!(state.agent_commands, before.agent_commands);
    assert_eq!(state.agent_command_keys, before.agent_command_keys);
    assert_eq!(state.agent_command_orders, before.agent_command_orders);
    assert!(state.queued_interrupts.is_empty());
    assert!(state.targeted_controls.is_empty());
}

#[tokio::test]
async fn queued_interrupt_keeps_only_one_priority_successor_and_leaves_other_input_queued() {
    let (store, agent, mut request, _) = prepared().await;
    request.pair.control.command.queue_capacity = 5;
    request.pair.message.queue_capacity = 5;
    let mut other = message_for(
        &request.pair.control.command,
        AgentCommand::message("other"),
    );
    other.key_sha256 = command_key_digest("other").unwrap();
    let CommandReservationResult::Created(other) = store.reserve_command(other).await.unwrap()
    else {
        panic!("expected a second queued command")
    };
    let mut second = request.clone();
    second.source = QueuedCancellationTarget {
        response_id: other.receipt.response_id.clone().unwrap(),
        source_command_id: other.receipt.envelope.command_id.clone(),
        expected_command_revision: other.revision,
    };
    second.pair.control.command.key_sha256 = command_key_digest("other-interrupt").unwrap();
    second.pair.control.command.envelope.command_id = AgentCommandId::generate();
    second.pair.message = message_for(&second.pair.control.command, prioritized("other"));
    let first = store.reserve_queued_interrupt(request).await.unwrap();
    assert_eq!(
        store.reserve_queued_interrupt(second).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
    let interrupt = store
        .claim_next_command(claim_request(&agent, "interrupt-worker"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(interrupt.receipt, first.pair.control.record.receipt);
    {
        let mut state = store.lock();
        let current = state.domain.agents.get_mut(&agent.id).unwrap();
        current.status = crate::sandbox::AgentStatus::Ready;
        current.conversation.active_turn = None;
        let control = state
            .agent_commands
            .get_mut(&interrupt.receipt.envelope.command_id)
            .unwrap();
        control.status = AgentResponseStatus::Completed;
        control.work.lease = None;
        state.agent_command_orders.get_mut(&agent.id).unwrap().lease = None;
    }
    let next = store
        .claim_next_command(claim_request(&agent, "next-worker"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.receipt, first.pair.message.receipt);
    assert_eq!(
        store.lock().agent_commands[&other.receipt.envelope.command_id],
        *other
    );
}

#[tokio::test]
async fn queued_interrupt_ignores_an_unfinished_successor_from_a_prior_agent_incarnation() {
    let (store, agent, mut request, _) = prepared().await;
    request.pair.control.command.queue_capacity = 3;
    request.pair.message.queue_capacity = 3;
    let mut old = message_for(&request.pair.control.command, prioritized("older agent"));
    old.admitted_at = "2026-09-04T00:00:00Z".into();
    old.key_sha256 = command_key_digest("earlier-interrupt").unwrap();
    let retained = old.record(4, 0, None).unwrap();
    let id = old.envelope.command_id.clone();
    {
        let mut state = store.lock();
        state.agent_commands.insert(id.clone(), retained.clone());
        state
            .agent_command_keys
            .insert((old.scope(), old.key_sha256), id.clone());
        state
            .agent_command_orders
            .get_mut(&agent.id)
            .unwrap()
            .last_order = 4;
    }
    let admitted = store.reserve_queued_interrupt(request).await.unwrap();
    assert_eq!(admitted.pair.message.receipt.agent_order, 6);
    assert_eq!(store.lock().agent_commands[&id], retained);
}

#[tokio::test]
async fn queued_interrupt_receipt_cannot_replay_as_an_unrelated_reservation() {
    let (store, _, request, _) = prepared().await;
    let original = store
        .reserve_queued_interrupt(request.clone())
        .await
        .unwrap();
    let before = store.lock().clone();
    // Force a stored key collision independently of public key derivation.
    assert_eq!(
        store
            .reserve_interrupting_message(request.pair.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        store
            .reserve_targeted_control(request.pair.control.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        store
            .reserve_command(request.pair.control.command.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        store
            .lookup_targeted_control(request.pair.control.clone())
            .await
            .unwrap(),
        Some(original.pair.control.clone())
    );
    assert_eq!(
        store.reserve_queued_interrupt(request).await.unwrap(),
        original
    );
    let state = store.lock();
    assert_eq!(state.agent_commands, before.agent_commands);
    assert_eq!(state.agent_command_orders, before.agent_command_orders);
    assert_eq!(state.queued_interrupts, before.queued_interrupts);
}

#[tokio::test]
async fn plain_pair_cannot_be_replayed_as_a_queued_interrupt() {
    let (store, agent, mut request, _) = prepared().await;
    request.pair.control.command.queue_capacity = 3;
    request.pair.message.queue_capacity = 3;
    let pair = store
        .reserve_interrupting_message(request.pair.clone())
        .await
        .unwrap();
    let before = store.list_queued_inputs(&agent.id).await.unwrap();
    assert_eq!(
        store
            .reserve_queued_interrupt(request.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::IdempotencyConflict
    );
    assert_eq!(
        store
            .reserve_interrupting_message(request.pair)
            .await
            .unwrap(),
        pair
    );
    assert_eq!(store.list_queued_inputs(&agent.id).await.unwrap(), before);
    assert!(store.lock().queued_interrupts.is_empty());
}

#[tokio::test]
async fn queued_interrupt_rolls_back_source_claim_both_keys_and_order_on_late_failure() {
    let (store, agent, mut request, _) = prepared().await;
    let source_id = &request.source.source_command_id;
    let claimed = {
        let mut state = store.lock();
        let mut queued = state.agent_commands[source_id].clone();
        let lane = state.agent_command_orders.get_mut(&agent.id).unwrap();
        assert!(lane
            .claim(&mut queued, &claim_request(&agent, "worker"))
            .unwrap());
        request.source.expected_command_revision = queued.revision;
        state
            .agent_commands
            .insert(source_id.clone(), queued.clone());
        queued
    };
    let before = store.lock().clone();
    let mut full = request.clone();
    full.pair.control.command.queue_capacity = 1;
    full.pair.message.queue_capacity = 1;
    assert_eq!(
        store.reserve_queued_interrupt(full).await.unwrap_err(),
        CommandLedgerError::QueueFull
    );
    assert_eq!(store.lock().agent_commands, before.agent_commands);
    assert_eq!(
        store.lock().agent_command_orders,
        before.agent_command_orders
    );
    let admitted = store
        .reserve_queued_interrupt(request.clone())
        .await
        .unwrap();
    let old = &claimed.work.lease.as_ref().unwrap().claim;
    assert_eq!(
        store
            .release_command_claim(old, crate::now_rfc3339())
            .await
            .unwrap_err(),
        CommandLedgerError::StaleClaim
    );
    {
        let mut state = store.lock();
        *state = before.clone();
        state
            .queued_interrupts
            .insert(admitted.pair.control.binding.command_id, admitted.binding);
    }
    assert_eq!(
        store.reserve_queued_interrupt(request).await.unwrap_err(),
        CommandLedgerError::Corrupt
    );
    let state = store.lock();
    assert_eq!(state.agent_commands, before.agent_commands);
    assert_eq!(state.agent_command_keys, before.agent_command_keys);
    assert_eq!(state.agent_command_orders, before.agent_command_orders);
    assert_eq!(state.targeted_controls, before.targeted_controls);
    assert_eq!(
        state.command_authorization_audits,
        before.command_authorization_audits
    );
}
