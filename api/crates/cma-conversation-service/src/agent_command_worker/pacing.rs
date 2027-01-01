use super::{
    now_rfc3339, AdmittedAgentCommand, AgentActor, AgentCommand, AgentCommandEnvelope,
    AgentResponseStatus, AgentSourceKind, Duration, UNCLAIMED_RECHECK_DELAY,
};

/// A dispatched command is checked again after the configured delay until it has
/// ended.
pub(super) fn recheck_delay(status: AgentResponseStatus, configured: Duration) -> Duration {
    if status.is_terminal() {
        Duration::ZERO
    } else {
        configured
    }
}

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
    let age = layer2_core::seconds_from_rfc3339(&now_rfc3339())
        .zip(layer2_core::seconds_from_rfc3339(
            &command.receipt.admitted_at,
        ))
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
    if !matches!(
        envelope.source.kind,
        AgentSourceKind::Api | AgentSourceKind::UserInterface
    ) || !matches!(
        envelope.actor,
        AgentActor::Human { .. } | AgentActor::Api { .. }
    ) || !matches!(envelope.command, AgentCommand::Message { .. })
    {
        return UNCLAIMED_RECHECK_DELAY;
    }
    let observed = layer2_core::seconds_from_rfc3339(now);
    let age = observed
        .zip(layer2_core::seconds_from_rfc3339(deadline))
        .filter(|(now, deadline)| now < deadline)
        .zip(layer2_core::seconds_from_rfc3339(admitted_at))
        .and_then(|((now, _), admitted)| now.checked_sub(admitted));
    match age {
        Some(0..30) => Duration::from_secs(1),
        Some(30..120) => Duration::from_secs(5),
        _ => UNCLAIMED_RECHECK_DELAY,
    }
}

/// Preserve the durable deadline while allowing a bounded scheduler to keep
/// scanning past blocked messages. A restart may shorten this process-local
/// cooldown; every attempt still rereads and reauthorizes the command.
pub(super) fn unclaimed_cooldown(command: &AdmittedAgentCommand, delay: Duration) -> Duration {
    let remaining = layer2_core::seconds_from_rfc3339(&command.queue_deadline)
        .and_then(|seconds| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
        .and_then(|deadline| deadline.duration_since(std::time::SystemTime::now()).ok())
        .unwrap_or_default();
    // A transient check must not defer the only eligible worker until expiry.
    if matches!(command.receipt.envelope.command, AgentCommand::Interrupt) && delay >= remaining {
        return remaining.min(super::CONTROL_RETRY_DELAY);
    }
    delay.min(remaining)
}

pub(super) fn prepare_recheck_delay(current: &AdmittedAgentCommand) -> Duration {
    if (matches!(current.receipt.envelope.actor, AgentActor::Channel { .. })
        && current.receipt.envelope.source.kind == AgentSourceKind::Channel)
        || current.queue_priority().0 == 0
    {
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
