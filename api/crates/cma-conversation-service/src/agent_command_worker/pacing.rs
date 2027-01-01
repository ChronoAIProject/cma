use super::{
    now_rfc3339,
    pacing_rules::{channel_message, early_recheck, interactive_message, prompt_recheck},
    record::{pause, sender, waiting},
    run_rules::dispatched_pause,
    waiting_rules::WorkKind,
    AdmittedAgentCommand, AgentCommandEnvelope, AgentResponseStatus, Duration,
    UNCLAIMED_RECHECK_DELAY,
};
use cma_conversation_domain::recheck_pace::{
    before_queue_deadline, message_recheck_seconds, recheck_cooldown,
};

/// A dispatched command is checked again after the configured delay until it has
/// ended.
pub(super) fn recheck_delay(status: AgentResponseStatus, configured: Duration) -> Duration {
    pause(dispatched_pause(
        status.is_terminal(),
        configured.as_nanos(),
    ))
}

pub(super) const SCOPE_RECHECK_DELAY: Duration = Duration::from_secs(2);

pub(super) fn is_channel_message(command: &AdmittedAgentCommand) -> bool {
    channel_message(sender(&command.receipt.envelope))
}

pub(super) fn unclaimed_recheck_delay(command: &AdmittedAgentCommand) -> Duration {
    // A transient observation must not add fifteen seconds to a fresh chat
    // message. Age the retry pace from its immutable admission receipt so a
    // sustained outage returns to normal polling, including after restarts.
    let now = layer2_core::seconds_from_rfc3339(&now_rfc3339());
    let admitted = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at);
    let envelope = &command.receipt.envelope;
    let early = early_recheck(sender(envelope), envelope.is_first_message());
    message_recheck_seconds(now, admitted, early)
        .map_or(UNCLAIMED_RECHECK_DELAY, Duration::from_secs)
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
    if !interactive_message(sender(envelope)) {
        return UNCLAIMED_RECHECK_DELAY;
    }
    let observed = layer2_core::seconds_from_rfc3339(now);
    let waiting = before_queue_deadline(observed, layer2_core::seconds_from_rfc3339(deadline));
    let admitted = layer2_core::seconds_from_rfc3339(admitted_at);
    message_recheck_seconds(observed, admitted, waiting)
        .map_or(UNCLAIMED_RECHECK_DELAY, Duration::from_secs)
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
    let cooldown = recheck_cooldown(
        waiting(command).kind == WorkKind::Interrupt,
        delay.as_nanos(),
        remaining.as_nanos(),
        super::CONTROL_RETRY_DELAY.as_nanos(),
    );
    u64::try_from(cooldown).map_or(remaining, Duration::from_nanos)
}

pub(super) fn prepare_recheck_delay(current: &AdmittedAgentCommand) -> Duration {
    if prompt_recheck(
        sender(&current.receipt.envelope),
        current.queue_priority().0,
    ) {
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
