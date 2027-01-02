use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_pacing, turn_preparation, PacingInput, PacingStep, PreparationCheck, PreparationStep,
};

use super::{
    now_rfc3339, AdmittedAgentCommand, AgentActor, AgentCommand, AgentCommandEnvelope,
    AgentSourceKind, Duration, UNCLAIMED_RECHECK_DELAY,
};

pub(super) const SCOPE_RECHECK_DELAY: Duration = Duration::from_secs(2);

pub(super) fn is_channel_message(command: &AdmittedAgentCommand) -> bool {
    matches!(command.receipt.envelope.actor, AgentActor::Channel { .. })
        && command.receipt.envelope.source.kind == AgentSourceKind::Channel
        && matches!(
            command.receipt.envelope.command,
            AgentCommand::Message { .. }
        )
}

pub(super) fn unclaimed_recheck_delay(command: &AdmittedAgentCommand) -> Duration {
    if !is_channel_message(command) && !command.receipt.envelope.is_first_message() {
        return UNCLAIMED_RECHECK_DELAY;
    }
    // A transient observation must not add fifteen seconds to a fresh chat
    // message. Age the retry pace from its immutable admission receipt so a
    // sustained outage returns to normal polling, including after restarts.
    let age = crate::seconds_from_rfc3339(&now_rfc3339())
        .zip(crate::seconds_from_rfc3339(&command.receipt.admitted_at))
        .and_then(|(now, admitted)| now.checked_sub(admitted));
    match age {
        Some(0..30) => Duration::from_secs(1),
        Some(30..120) => Duration::from_secs(5),
        _ => UNCLAIMED_RECHECK_DELAY,
    }
}

/// Transient ownership contention or handoff should recheck promptly instead
/// of waiting the full 15s unclaimed interval.
pub(super) fn scope_recheck_delay(command: &AdmittedAgentCommand) -> Duration {
    unclaimed_recheck_delay(command).min(SCOPE_RECHECK_DELAY)
}

/// An already authorized interactive (API or UI) message may be waiting only
/// for startup, connection publication, or the first prompt. Recheck promptly
/// for a bounded age without changing its lane, receipt, queue deadline, or
/// authorization requirements on the next attempt.
pub(super) fn api_message_recheck_delay(
    envelope: &AgentCommandEnvelope,
    admitted_at: &str,
    deadline: &str,
    now: &str,
) -> Duration {
    let input = PacingInput::Append {
        interactive_source: matches!(
            envelope.source.kind,
            AgentSourceKind::Api | AgentSourceKind::UserInterface
        ),
        ordinary_actor: matches!(envelope.actor, AgentActor::Human { .. } | AgentActor::Api { .. }),
        message: matches!(envelope.command, AgentCommand::Message { .. }),
        now: crate::seconds_from_rfc3339(now),
        deadline: crate::seconds_from_rfc3339(deadline),
        admitted: crate::seconds_from_rfc3339(admitted_at),
    };
    match turn_pacing(input) {
        PacingStep::OneSecond => Duration::from_secs(1),
        PacingStep::FiveSeconds => Duration::from_secs(5),
        _ => UNCLAIMED_RECHECK_DELAY,
    }
}

/// Preserve the durable deadline while allowing a bounded scheduler to keep
/// scanning past blocked messages. A restart may shorten this process-local
/// cooldown; every attempt still rereads and reauthorizes the command.
pub(super) fn unclaimed_cooldown(command: &AdmittedAgentCommand, delay: Duration) -> Duration {
    let remaining = crate::seconds_from_rfc3339(&command.queue_deadline)
        .and_then(|seconds| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
        .and_then(|deadline| deadline.duration_since(std::time::SystemTime::now()).ok())
        .unwrap_or_default();
    // A transient check must not defer the only eligible worker until expiry.
    let input = PacingInput::Cooldown {
        interrupt: matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
        requested: delay.as_nanos(),
        remaining: remaining.as_nanos(),
        control: super::CONTROL_RETRY_DELAY.as_nanos(),
    };
    match turn_pacing(input) {
        PacingStep::Requested => delay,
        PacingStep::Control => super::CONTROL_RETRY_DELAY,
        _ => remaining,
    }
}

// formal: blocked — Select the preparation delay before reading the admission age. | Wall clock and retained command queue priority | turn_preparation chooses the fast path and turn_pacing ages the other messages. | sandbox::agent_io::worker::pacing_tests::preparation_rechecks_channel_and_interrupt_after_turn_without_aging
pub(super) fn prepare_recheck_delay(current: &AdmittedAgentCommand) -> Duration {
    let delay = PreparationCheck::Delay {
        channel_actor: matches!(current.receipt.envelope.actor, AgentActor::Channel { .. }),
        channel_source: current.receipt.envelope.source.kind == AgentSourceKind::Channel,
        priority: current.queue_priority().0,
    };
    if turn_preparation::<()>(delay) == PreparationStep::Fast {
        Duration::from_millis(250)
    } else {
        api_message_recheck_delay(
            &current.receipt.envelope,
            &current.receipt.admitted_at,
            &current.queue_deadline,
            &now_rfc3339(),
        )
    }
}

pub(super) async fn bounded<T>(
    work: impl std::future::Future<Output = Result<T, super::CommandLedgerError>>,
) -> Result<T, super::CommandLedgerError> {
    tokio::time::timeout(super::IO_BOUND, work)
        .await
        .map_err(|_| super::CommandLedgerError::Unavailable)?
}
