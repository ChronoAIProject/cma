//! Adopt only output progress of the original turn when releasing a reconnect claim.
use layer2_core::sandbox::{Agent, AgentStatus, FirstMessageDelivery};
use std::time::SystemTime;

pub(in crate::sandbox) fn same_recovery_claim(
    claimed: &Agent,
    current: &Agent,
    holder: &str,
    now: SystemTime,
) -> bool {
    let Some(turn) = claimed.conversation.active_turn else {
        return false;
    };
    let previous_preferences = &claimed.conversation.preferences;
    let preferences = &current.conversation.preferences;
    if current.revision < claimed.revision
        || current.conversation.last_seq < claimed.conversation.last_seq
        || preferences.revision < previous_preferences.revision
        || (preferences.title != previous_preferences.title
            && preferences.revision == previous_preferences.revision)
        || preferences.validate().is_err()
        || current.work != claimed.work
        || current.work.lease.as_ref().is_none_or(|lease| {
            lease.holder != holder
                || lease.fence == 0
                || layer2_core::seconds_from_rfc3339(&lease.expires_at).is_none_or(|expires| {
                    now.duration_since(SystemTime::UNIX_EPOCH)
                        .map_or(true, |age| age.as_secs() >= expires)
                })
        })
    {
        return false;
    }
    if !matches!(
        claimed.status,
        AgentStatus::Working | AgentStatus::WaitingApproval
    ) || !matches!(
        (current.status, current.conversation.active_turn),
        (AgentStatus::Ready, None) | (AgentStatus::Working | AgentStatus::WaitingApproval, Some(_))
    ) || current
        .conversation
        .active_turn
        .is_some_and(|active| active != turn)
    {
        return false;
    }
    if claimed
        .conversation
        .observations
        .task_acceptance
        .as_ref()
        .map(|task| (&task.task_id, task.turn_sequence))
        != current
            .conversation
            .observations
            .task_acceptance
            .as_ref()
            .map(|task| (&task.task_id, task.turn_sequence))
    {
        return false;
    }
    let mut normalized = current.clone();
    if claimed.ready_at.is_none()
        && current.status == AgentStatus::Ready
        && current.conversation.active_turn.is_none()
    {
        normalized.ready_at = None;
    }
    normalized.status = claimed.status;
    normalized.conversation.active_turn = Some(turn);
    normalized.conversation.observations = claimed.conversation.observations.clone();
    if let (Some(before), Some(after)) = (
        &claimed.conversation.first_message,
        &mut normalized.conversation.first_message,
    ) {
        let mut expected = before.clone();
        if after.execution_observed_at != before.execution_observed_at {
            let Some(at) = &after.execution_observed_at else {
                return false;
            };
            if expected.mark_execution_observed(at.clone()).is_err() {
                return false;
            }
        }
        if after.state != expected.state {
            let result = match after.state {
                FirstMessageDelivery::Completed => match &after.completed_at {
                    Some(at) => expected.complete(at.clone()),
                    None => return false,
                },
                FirstMessageDelivery::Failed => match &after.failure {
                    Some(failure) => expected.fail(failure.clone()),
                    None => return false,
                },
                _ => return false,
            };
            if result.is_err() {
                return false;
            }
        }
        if expected != *after {
            return false;
        }
        *after = before.clone();
    }
    if let (Some(before), Some(after)) = (
        &claimed.conversation.operation,
        &mut normalized.conversation.operation,
    ) {
        if before != after {
            let Some(at) = &after.execution_observed_at else {
                return false;
            };
            let mut expected = before.clone();
            if expected.mark_execution_observed(at.clone()).is_err() || expected != *after {
                return false;
            }
        }
        *after = before.clone();
    }
    for (before, after) in claimed
        .conversation
        .queued_messages
        .iter()
        .zip(&mut normalized.conversation.queued_messages)
    {
        if before != after {
            let mut expected = before.clone();
            if expected.mark_execution_observed().is_err() || expected != *after {
                return false;
            }
        }
        *after = before.clone();
    }
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized.conversation.preferences.title = previous_preferences.title.clone();
    normalized.conversation.preferences.revision = previous_preferences.revision;
    normalized == *claimed
}
