//! What a turn timeout publishes about its approval waits.
use super::resolution::ApprovalResolution;
use super::waits::{episode_end_ms, ApprovalOperation};
use crate::agent_log_records::{AgentLogKind, ExternalApprovalResolution};
use crate::turn_timeout::state::{TimeoutDisposition, TurnTimeoutCause};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_rules_spec.rs");

/// Times and outcome of one wait. A resolved wait has no times.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservedWait {
    pub start_ms: i64,
    pub deadline_ms: i64,
    pub resolution: Option<ExternalApprovalResolution>,
}

/// One wait under its public ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalView {
    pub id: String,
    pub provider: String,
    pub wait: ObservedWait,
}

// Rule — A provider's answer stays final; without one, a terminal or superseded timeout ends the wait.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures wait_outcome_rule(resolution, disposition, cause, outcome),
))]
pub fn wait_outcome(
    resolution: Option<ApprovalResolution>,
    disposition: TimeoutDisposition,
    cause: TurnTimeoutCause,
) -> Option<ExternalApprovalResolution> {
    match resolution {
        Some(ApprovalResolution::Approved) => Some(ExternalApprovalResolution::Approved),
        Some(ApprovalResolution::Denied) => Some(ExternalApprovalResolution::Denied),
        Some(ApprovalResolution::Expired) => Some(ExternalApprovalResolution::Expired),
        Some(ApprovalResolution::Disconnected) => Some(ExternalApprovalResolution::Disconnected),
        None => match disposition {
            TimeoutDisposition::Dormant | TimeoutDisposition::Armed => None,
            TimeoutDisposition::Superseded => Some(ExternalApprovalResolution::Cancelled),
            TimeoutDisposition::Terminal { .. } => Some(match cause {
                TurnTimeoutCause::ServiceDeadline | TurnTimeoutCause::ApprovalBudget => {
                    ExternalApprovalResolution::TimedOut
                }
                TurnTimeoutCause::ApprovalDenied
                | TurnTimeoutCause::ApprovalExpired
                | TurnTimeoutCause::ApprovalDisconnected => ExternalApprovalResolution::Cancelled,
            }),
        },
    }
}

// Rule — An operation is visible once its wait started; an open wait shows its start and its earliest deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(wait =>
    ensures observed_wait_rule(operation, disposition, cause, episode_ms, exhausted_at_ms, wait),
))]
pub fn observed_wait(
    operation: &ApprovalOperation,
    disposition: TimeoutDisposition,
    cause: TurnTimeoutCause,
    episode_ms: i64,
    exhausted_at_ms: Option<i64>,
) -> Option<ObservedWait> {
    let Some(start_ms) = operation.started_at_ms else {
        return None;
    };
    let resolution = wait_outcome(operation.resolution, disposition, cause);
    if resolution.is_some() {
        return Some(ObservedWait {
            start_ms: 0,
            deadline_ms: 0,
            resolution,
        });
    }
    let end = episode_end_ms(start_ms, operation.expires_at_ms, episode_ms);
    let deadline_ms = match exhausted_at_ms {
        Some(exhausted) if exhausted < end => exhausted,
        _ => end,
    };
    Some(ObservedWait {
        start_ms,
        deadline_ms,
        resolution,
    })
}

// Rule — Two outcomes are the same only when both are absent or both name the same resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_outcome_rule(left, right, same)))]
pub fn same_outcome(
    left: Option<ExternalApprovalResolution>,
    right: Option<ExternalApprovalResolution>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left as u8 == right as u8,
        _ => false,
    }
}

// Rule — A wait is published again only when its ID, provider, times or outcome differ from every earlier view.
#[cfg_attr(verus_keep_ghost, verus_spec(published =>
    ensures published_view_rule(before, view, published),
))]
pub fn already_published(before: &[ApprovalView], view: &ApprovalView) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= before.len(),
            forall |i: int| 0 <= i < index ==> !same_view(#[trigger] before@[i], *view),
        decreases before.len() - index,
    ))]
    while index < before.len() {
        let old = &before[index];
        if old.id.as_str() == view.id.as_str()
            && old.provider.as_str() == view.provider.as_str()
            && old.wait.start_ms == view.wait.start_ms
            && old.wait.deadline_ms == view.wait.deadline_ms
            && same_outcome(old.wait.resolution, view.wait.resolution)
        {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Events follow only from an earlier state of the same turn and action, and one revision has one state.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    ensures event_history_rule(same_turn, same_action, same_state, revision, previous_revision, follows),
))]
pub fn history_follows(
    same_turn: bool,
    same_action: bool,
    same_state: bool,
    revision: u64,
    previous_revision: u64,
) -> bool {
    same_turn
        && same_action
        && previous_revision <= revision
        && (previous_revision != revision || same_state)
}

// Rule — A wait with an outcome is published as resolved, an open one as requested with its two times.
#[cfg_attr(verus_keep_ghost, verus_spec(event =>
    ensures approval_event_rule(view, turn_sequence, revision, waiting_since, deadline_at, event),
))]
pub fn approval_event<Payload>(
    view: ApprovalView,
    turn_sequence: u64,
    revision: u64,
    waiting_since: String,
    deadline_at: String,
) -> AgentLogKind<Payload> {
    match view.wait.resolution {
        Some(resolution) => AgentLogKind::ExternalApprovalResolved {
            approval_id: view.id,
            provider: view.provider,
            turn_sequence,
            revision,
            resolution,
        },
        None => AgentLogKind::ExternalApprovalRequested {
            approval_id: view.id,
            provider: view.provider,
            turn_sequence,
            revision,
            waiting_since,
            deadline_at,
        },
    }
}
