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
// formal: core — Say when a dispatched command is checked again. | Record status | Read whether the status is final. | agent_command_worker::run_rules::dispatched_pause
pub(super) fn recheck_delay(status: AgentResponseStatus, configured: Duration) -> Duration {
    pause(dispatched_pause(
        record::work_state(status),
        configured.as_nanos(),
    ))
}

pub(super) const SCOPE_RECHECK_DELAY: Duration = Duration::from_secs(2);

// formal: core — Say whether the record is a channel message. | In-memory record | Read its actor, source and command. | agent_command_worker::pacing_rules::channel_message
pub(super) fn is_channel_message(command: &AdmittedAgentCommand) -> bool {
    channel_message(sender(&command.receipt.envelope))
}

// formal: core — Say when a command is looked at again after a transient refusal. | Clock and record | The age counts from the admission, so a long outage returns to the normal pace. Also decided by agent_command_worker::pacing_rules::early_recheck. | cma_conversation_domain::recheck_pace::message_recheck_seconds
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
// formal: no decision — Take the pace of an unclaimed command, at most two seconds.
pub(super) fn scope_recheck_delay(command: &AdmittedAgentCommand) -> Duration {
    unclaimed_recheck_delay(command).min(SCOPE_RECHECK_DELAY)
}

/// An already authorized interactive (API or UI) message may be waiting only
/// for startup, connection publication, or the first prompt. Recheck promptly
/// for a bounded age without changing its lane, receipt, queue deadline, or
/// authorization requirements on the next attempt.
// formal: core — Say when a message of a person or an API client is looked at again. | RFC3339 times | Any other command keeps the normal pace. Also decided by agent_command_worker::pacing_rules::interactive_message, cma_conversation_domain::recheck_pace::before_queue_deadline. | cma_conversation_domain::recheck_pace::message_recheck_seconds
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
// formal: core — Keep a pause within the queue of its command. | Clock and record | An unreadable or past deadline leaves no time. | cma_conversation_domain::recheck_pace::recheck_cooldown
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

// formal: core — Say when a prepared command is looked at again. | Clock and record | A prompt recheck comes after a quarter of a second. Every other command keeps the pace of its message. | agent_command_worker::pacing_rules::prompt_recheck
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

// formal: no decision — Wait for the work within its bound and report the end of the bound as unavailable.
pub(super) async fn bounded<T>(
    work: impl std::future::Future<Output = Result<T, super::CommandLedgerError>>,
) -> Result<T, super::CommandLedgerError> {
    tokio::time::timeout(super::IO_BOUND, work)
        .await
        .map_err(|_| super::CommandLedgerError::Unavailable)?
}
