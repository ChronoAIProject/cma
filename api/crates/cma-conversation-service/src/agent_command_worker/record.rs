//! Read from a command record and its Agent the values that the worker rules compare.

use super::{
    claim_rules::{ClaimView, LastOperation},
    discovery_rules::{HeadState, TurnHead},
    now_rfc3339,
    pacing_rules::{Actor, Sender, Source},
    run_rules::{FundingAnswer, Proof, Readiness, ReconcileEnd},
    settle_rules::{Attempt, HeldClaim},
    waiting_rules::{Waiting, WorkKind, WorkLease, WorkState},
    AdmittedAgentCommand, AgentActor, AgentCommand, AgentCommandEnvelope, AgentResponseStatus,
    AgentSourceKind, CommandAttempt, CommandClaim, CommandFailureCode, CommandLedgerError,
    CommandReadiness, Duration, QueuedCommandAuthorization,
};
use layer2_core::{
    sandbox::{
        agent_io::{AdmissionReceipt, CommandReconcileHead},
        Agent, AgentOperationKind, AgentStatus, QueuedMessageState,
    },
    seconds_from_rfc3339,
};

// formal: no decision — Read the clock in whole seconds.
pub(super) fn current_seconds() -> Option<u64> {
    seconds_from_rfc3339(&now_rfc3339())
}

// formal: no decision — Turn the nanoseconds of a rule into a pause of the same length.
pub(super) fn pause(nanoseconds: u128) -> Duration {
    u64::try_from(nanoseconds).map_or(Duration::MAX, Duration::from_nanos)
}

// formal: blocked — Name a Stop by its command and a follow-up by the checked selector of the envelope. | Command envelope of Conversation types | Every other command has one common name. | record_names::every_command_has_its_kind
pub(super) fn work_kind(envelope: &AgentCommandEnvelope) -> WorkKind {
    if envelope.command == AgentCommand::Interrupt {
        WorkKind::Interrupt
    } else if envelope.is_interactive_followup() {
        WorkKind::Followup
    } else {
        WorkKind::Other
    }
}

// formal: blocked — Name the state of a command for the worker. | Response status of Conversation types | The three final states have one name, and so have the two running ones. | record_names::every_status_has_its_state
pub(super) const fn work_state(status: AgentResponseStatus) -> WorkState {
    match status {
        AgentResponseStatus::Queued => WorkState::Queued,
        AgentResponseStatus::InProgress | AgentResponseStatus::WaitingAction => WorkState::Running,
        AgentResponseStatus::Completed
        | AgentResponseStatus::Failed
        | AgentResponseStatus::Cancelled => WorkState::Ended,
    }
}

// formal: no decision — Copy the kind, state, dispatch, lease time and deadline of one record.
pub(super) fn waiting(command: &AdmittedAgentCommand) -> Waiting {
    Waiting {
        kind: work_kind(&command.receipt.envelope),
        state: work_state(command.status),
        dispatched: command.work.dispatch.is_some(),
        lease: command
            .work
            .lease
            .as_ref()
            .map_or(WorkLease::Free, |lease| {
                WorkLease::Until(seconds_from_rfc3339(&lease.expires_at))
            }),
        deadline: seconds_from_rfc3339(&command.queue_deadline),
    }
}

// formal: no decision — Read the time of the last deferred attempt.
pub(super) fn retry_after(command: &AdmittedAgentCommand) -> Option<u64> {
    command
        .work
        .deferred_attempts
        .last()
        .and_then(|attempt| seconds_from_rfc3339(&attempt.retry_after))
}

// formal: blocked — Name the actor, the source and the presence of a message. | Command envelope of Conversation types | Actors and sources that no rule of the worker names have one common name. | record_names::every_sender_has_its_name
pub(super) fn sender(envelope: &AgentCommandEnvelope) -> Sender {
    Sender {
        actor: match envelope.actor {
            AgentActor::Human { .. } => Actor::Human,
            AgentActor::Api { .. } => Actor::Api,
            AgentActor::Channel { .. } => Actor::Channel,
            _ => Actor::Other,
        },
        source: match envelope.source.kind {
            AgentSourceKind::UserInterface => Source::UserInterface,
            AgentSourceKind::Api => Source::Api,
            AgentSourceKind::Channel => Source::Channel,
            _ => Source::Other,
        },
        message: matches!(envelope.command, AgentCommand::Message { .. }),
    }
}

// formal: blocked — Compare every field of two receipts. | Admission receipt of Conversation types | One different field makes two receipts. | record_names::a_receipt_is_the_same_only_in_every_field
pub(super) fn same_receipt(left: &AdmissionReceipt, right: &AdmissionReceipt) -> bool {
    left == right
}

// formal: blocked — Compare every field of two records of one command. | Layer 2 command record | One different field makes two records, also in the work of the command. | record_names::a_record_is_the_same_only_in_every_field
pub(super) fn same_record(left: &AdmittedAgentCommand, right: &AdmittedAgentCommand) -> bool {
    left == right
}

// formal: no decision — Name the authority that a check returned. A proof to revive is compared with the whole command.
pub(super) fn proof(
    authority: Option<&QueuedCommandAuthorization>,
    current: &AdmittedAgentCommand,
) -> Proof {
    match authority {
        None => Proof::Absent,
        Some(QueuedCommandAuthorization::Execute(_)) => Proof::Execute,
        Some(QueuedCommandAuthorization::Revive(proof)) => Proof::Revive {
            same_command: same_record(proof.command(), current),
        },
    }
}

// formal: blocked — Name the answer of a readiness check for its report. | Readiness answer of Conversation Domain | A retry, a wait for an attachment and a refusal have one name. | record_names::every_readiness_has_its_name
pub(super) fn readiness(answer: CommandReadiness) -> Readiness {
    match answer {
        CommandReadiness::Ready => Readiness::Ready,
        CommandReadiness::NeedsPreparation => Readiness::Preparation,
        CommandReadiness::WaitingForActiveTurn => Readiness::ActiveTurn,
        CommandReadiness::Retry
        | CommandReadiness::WaitingForAttachment
        | CommandReadiness::Reject(_) => Readiness::Other,
    }
}

// formal: no decision — Name the answer of an attempt and keep the code of a refusal.
pub(super) fn attempt(answer: CommandAttempt) -> Attempt<CommandFailureCode> {
    match answer {
        CommandAttempt::Finished => Attempt::Finished,
        CommandAttempt::Retry => Attempt::Retry,
        CommandAttempt::RetryAttachment => Attempt::RetryAttachment,
        CommandAttempt::Reject(code) => Attempt::Reject(code),
    }
}

// formal: no decision — Borrow the identity of a command for the comparison of its claim.
pub(super) fn claim_view<'a>(
    holder: &'a str,
    agent: &'a layer2_core::AgentId,
    command: &'a AdmittedAgentCommand,
) -> ClaimView<'a> {
    ClaimView {
        holder,
        agent: agent.as_str(),
        key: &command.key_sha256,
        target_turn: command.target_turn,
        revision: command.revision,
    }
}

// formal: no decision — Borrow the four values that name one claim.
pub(super) fn held_claim(claim: &CommandClaim) -> HeldClaim<'_> {
    HeldClaim {
        agent: claim.agent_id.as_str(),
        command: claim.command_id.as_str(),
        holder: &claim.holder,
        fence: claim.fence,
    }
}

// formal: blocked — Name how a reconciliation ended. | Ledger error of its owner | Every refusal but a stale claim has one name. | record_names::only_a_stale_claim_has_its_own_name
pub(super) fn reconcile_end<T>(result: &Result<T, CommandLedgerError>) -> ReconcileEnd {
    match result {
        Ok(_) => ReconcileEnd::Done,
        Err(CommandLedgerError::StaleClaim) => ReconcileEnd::StaleClaim,
        Err(_) => ReconcileEnd::Refused,
    }
}

// formal: no decision — Name the three answers of a timed settlement one by one.
pub(super) fn funding_answer<T, E, Late>(result: &Result<Result<T, E>, Late>) -> FundingAnswer {
    match result {
        Ok(Ok(_)) => FundingAnswer::Settled,
        Ok(Err(_)) => FundingAnswer::Refused,
        Err(_) => FundingAnswer::Late,
    }
}

// formal: blocked — Name a Stop among the operations of an Agent. | Operation kind of Conversation types | Every other kind has one common name. | record_names::every_operation_has_its_name
pub(super) fn named_operation(kind: AgentOperationKind, blocks: bool) -> LastOperation {
    if kind == AgentOperationKind::Interrupt {
        LastOperation::Stop { blocks }
    } else {
        LastOperation::Other { blocks }
    }
}

// formal: no decision — Read the kind of the last operation of an Agent, and from its owner whether it still blocks the next one.
pub(super) fn last_operation(agent: &Agent) -> LastOperation {
    agent
        .conversation
        .operation
        .as_ref()
        .map_or(LastOperation::Absent, |operation| {
            named_operation(operation.intent.kind(), operation.blocks_dispatch())
        })
}

// formal: blocked — Say whether a queued message still waits for its delivery. | Queued message state of Sandbox Domain | Only a delivered message no longer waits. | record_names::only_a_delivered_message_is_done
pub(super) fn undelivered(state: QueuedMessageState) -> bool {
    state != QueuedMessageState::Delivered
}

// formal: blocked — Name the state of an Agent for the scheduler. | Agent status of Sandbox Domain | A working Agent has its own name; the owner says which others are live. | record_names::every_agent_state_has_its_name
pub(super) fn head_state(status: AgentStatus) -> HeadState {
    if status == AgentStatus::Working {
        HeadState::Working
    } else if status.is_live() {
        HeadState::Live
    } else {
        HeadState::Ended
    }
}

// formal: no decision — Borrow the state, runtime and turn of one reconciliation head.
pub(super) fn turn_head(head: &CommandReconcileHead) -> TurnHead<'_> {
    TurnHead {
        agent: head.agent_id.as_str(),
        state: head_state(head.status),
        generation: head.runtime_generation,
        last_sequence: head.last_seq,
        active_turn: head.active_turn,
    }
}
