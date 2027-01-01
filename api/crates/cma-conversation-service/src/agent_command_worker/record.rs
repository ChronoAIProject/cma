//! Read from a command record and its Agent the values that the worker rules compare.

use super::{
    claim_rules::{ClaimView, LastOperation},
    discovery_rules::{HeadState, TurnHead},
    now_rfc3339,
    pacing_rules::{Actor, Sender, Source},
    run_rules::{Proof, Readiness},
    settle_rules::Attempt,
    waiting_rules::{Waiting, WorkKind, WorkLease, WorkState},
    AdmittedAgentCommand, AgentActor, AgentCommand, AgentCommandEnvelope, AgentResponseStatus,
    AgentSourceKind, CommandAttempt, CommandFailureCode, CommandReadiness, Duration,
    QueuedCommandAuthorization,
};
use layer2_core::{
    sandbox::{agent_io::CommandReconcileHead, Agent, AgentOperationKind, AgentStatus},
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

// formal: no decision — Copy the kind, state, dispatch, lease time and deadline of one record. | The envelope names a follow-up by its own checked selector.
pub(super) fn waiting(command: &AdmittedAgentCommand) -> Waiting {
    let envelope = &command.receipt.envelope;
    Waiting {
        kind: if envelope.command == AgentCommand::Interrupt {
            WorkKind::Interrupt
        } else if envelope.is_interactive_followup() {
            WorkKind::Followup
        } else {
            WorkKind::Other
        },
        state: if command.status == AgentResponseStatus::Queued {
            WorkState::Queued
        } else if command.status.is_terminal() {
            WorkState::Ended
        } else {
            WorkState::Running
        },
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

// formal: no decision — Copy the actor, the source and the presence of a message from the envelope.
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

// formal: no decision — Name the authority that a check returned and compare its whole command with this one.
pub(super) fn proof(
    authority: Option<&QueuedCommandAuthorization>,
    current: &AdmittedAgentCommand,
) -> Proof {
    match authority {
        None => Proof::Absent,
        Some(QueuedCommandAuthorization::Execute(_)) => Proof::Execute,
        Some(QueuedCommandAuthorization::Revive(proof)) => Proof::Revive {
            same_command: proof.command() == current,
        },
    }
}

// formal: no decision — Name the answer of a readiness check for its report.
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

// formal: no decision — Name the last operation of an Agent and whether it still blocks the next one.
pub(super) fn last_operation(agent: &Agent) -> LastOperation {
    match &agent.conversation.operation {
        None => LastOperation::Absent,
        Some(operation) => {
            let blocks = operation.blocks_dispatch();
            if operation.intent.kind() == AgentOperationKind::Interrupt {
                LastOperation::Stop { blocks }
            } else {
                LastOperation::Other { blocks }
            }
        }
    }
}

// formal: no decision — Borrow the state, runtime and turn of one reconciliation head.
pub(super) fn turn_head(head: &CommandReconcileHead) -> TurnHead<'_> {
    TurnHead {
        agent: head.agent_id.as_str(),
        state: if head.status == AgentStatus::Working {
            HeadState::Working
        } else if head.status.is_live() {
            HeadState::Live
        } else {
            HeadState::Ended
        },
        generation: head.runtime_generation,
        last_sequence: head.last_seq,
        active_turn: head.active_turn,
    }
}
