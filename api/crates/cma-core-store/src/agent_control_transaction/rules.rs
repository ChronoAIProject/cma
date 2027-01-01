//! What a control still holds after an unknown commit, and which Agent and lease one of its writes names.
use crate::agent_control_receipt::rules::{ControlKind, ControlSubject};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The control that a caller scheduled, with the Agent revision that it expected.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ScheduledControl<'a> {
    pub kind: ControlKind,
    pub operation: &'a str,
    pub target_revision: u64,
}

/// The status and the revision of one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AgentState {
    pub status: AgentStatus,
    pub revision: u64,
}

/// The values that never change during the life of one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Incarnation<'a, P, O> {
    pub subject: ControlSubject<'a>,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub created_at: &'a str,
    pub profile: &'a P,
    pub origin: &'a O,
}

/// The fence that an earlier operation reserved for its successor, as it is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredReservation<'a> {
    Absent,
    /// The field is there and holds no document.
    Unreadable,
    Named {
        operation: Option<&'a str>,
        fence: Option<i64>,
    },
}

/// How a write names the fence that first admitted its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginGuard<T> {
    Equal(T),
    Absent,
}

// Rule — A Stop on its way holds a Stop operation and a Delete on its way or done holds a Delete operation. No other control holds one.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_operation_rule(kind, scheduled, held)))]
pub fn held_operation(kind: ControlKind, scheduled: AgentStatus) -> Option<MajorOpKind> {
    match (kind, scheduled) {
        (ControlKind::Stop, AgentStatus::Stopping) => Some(MajorOpKind::StopAgent),
        (ControlKind::Delete, AgentStatus::Deleting | AgentStatus::Deleted) => {
            Some(MajorOpKind::DeleteAgent)
        }
        _ => None,
    }
}

// Rule — A Stop is over in a stopped Agent and a Delete in a deleted one.
#[cfg_attr(verus_keep_ghost, verus_spec(over => ensures operation_over_rule(kind, status, over)))]
pub fn operation_over(kind: MajorOpKind, status: AgentStatus) -> bool {
    matches!(
        (kind, status),
        (MajorOpKind::StopAgent, AgentStatus::Stopped)
            | (MajorOpKind::DeleteAgent, AgentStatus::Deleted)
    )
}

// Rule — The Agent holds the scheduled operation only at its scheduled revision or a later one, with the same ID and kind. Its receipt stands one revision after the one that the caller expected.
#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures held_receipt_rule(held, control, stored, states, receipt)))]
pub fn held_receipt(
    held: MajorOpKind,
    control: &ScheduledControl<'_>,
    stored: Option<(&str, MajorOpKind)>,
    states: (AgentState, AgentState),
) -> Option<u64> {
    let (operation, kind) = stored?;
    let (current, scheduled) = states;
    if operation == control.operation
        && kind as u8 == held as u8
        && current.revision >= scheduled.revision
    {
        control.target_revision.checked_add(1)
    } else {
        None
    }
}

// Rule — A held operation is kept while its Agent is unchanged and after it is over. A deleted Agent also needs its settled Delete, and it is asked first.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires settled.requires(()), unchanged.requires(()),
        crate::rules::answers_once(settled),
        crate::rules::answers_once(unchanged),
    ensures held_outcome_rule(held, status, settled, unchanged, kept),
))]
pub fn held_outcome<D: FnOnce() -> bool, E: FnOnce() -> bool>(
    held: MajorOpKind,
    status: AgentStatus,
    settled: D,
    unchanged: E,
) -> bool {
    if matches!(status, AgentStatus::Deleted) && !settled() {
        return false;
    }
    operation_over(held, status) || unchanged()
}

// Rule — Any other control is kept at its scheduled revision or a later one, by an unchanged Agent or by one that is still in its workflow.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires unchanged.requires(()), continues.requires(()),
        crate::rules::answers_once(unchanged),
        crate::rules::answers_once(continues),
    ensures workflow_outcome_rule(current, scheduled, unchanged, continues, kept),
))]
pub fn workflow_outcome<E: FnOnce() -> bool, C: FnOnce() -> bool>(
    current: u64,
    scheduled: u64,
    unchanged: E,
    continues: C,
) -> bool {
    current >= scheduled && (unchanged() || continues())
}

// Rule — A control is kept only with the receipt of its revision, by the same Agent and with its outcome. Each one is asked only after the one before it holds.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires same.requires(()), outcome.requires(()),
        forall |revision: u64| #[trigger] recorded.requires((revision,)),
        crate::rules::answers_once_always(recorded),
        crate::rules::answers_once(same),
        crate::rules::answers_once(outcome),
    ensures control_kept_rule(revision, recorded, same, outcome, kept),
))]
pub fn control_kept<R: FnOnce(u64) -> bool, S: FnOnce() -> bool, O: FnOnce() -> bool>(
    revision: Option<u64>,
    recorded: R,
    same: S,
    outcome: O,
) -> bool {
    match revision {
        Some(revision) => recorded(revision) && same() && outcome(),
        None => false,
    }
}

// Rule — Two reads show the same Agent only with equal lineage, creation, profile and origin.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires
        same_profile.requires((current.profile, expected.profile)),
        same_origin.requires((current.origin, expected.origin)),
        crate::rules::answers_once_for(same_profile, current.profile, expected.profile),
        crate::rules::answers_once_for(same_origin, current.origin, expected.origin),
    ensures incarnation_rule(current, expected, same_profile, same_origin, same),
))]
pub fn same_incarnation<'a, P, O, F, G>(
    current: Incarnation<'a, P, O>,
    expected: Incarnation<'a, P, O>,
    same_profile: F,
    same_origin: G,
) -> bool
where
    F: FnOnce(&'a P, &'a P) -> bool,
    G: FnOnce(&'a O, &'a O) -> bool,
{
    current.subject.agent == expected.subject.agent
        && current.subject.worktree == expected.subject.worktree
        && current.subject.workspace == expected.subject.workspace
        && current.subject.sandbox == expected.subject.sandbox
        && current.subject.owner == expected.subject.owner
        && current.creation_key == expected.creation_key
        && current.creation_fingerprint == expected.creation_fingerprint
        && current.created_at == expected.created_at
        && same_profile(current.profile, expected.profile)
        && same_origin(current.origin, expected.origin)
}

// Rule — The Agent still runs under this lease only with a stored lease that renews it and the one of the expected Agent, and with no other change.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires otherwise_equal.requires(()),
        crate::rules::answers_once(otherwise_equal),
    ensures renewed_agent_rule(stored, lease, expected, otherwise_equal, kept),
))]
pub fn renewed_agent<E: FnOnce() -> bool>(
    stored: Option<&ActiveOpLease>,
    lease: &ActiveOpLease,
    expected: Option<&ActiveOpLease>,
    otherwise_equal: E,
) -> bool {
    let Some(stored) = stored else {
        return false;
    };
    let renews_expected = match expected {
        Some(expected) => stored.renews(expected),
        None => true,
    };
    stored.renews(lease) && renews_expected && otherwise_equal()
}

// Rule — A lease with an admitted fence selects only that fence, and one without it selects only a row without one.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures origin_guard_rule(stored, guard)))]
pub fn origin_guard<T>(stored: Option<T>) -> OriginGuard<T> {
    match stored {
        Some(fence) => OriginGuard::Equal(fence),
        None => OriginGuard::Absent,
    }
}

// Rule — The next fence is one higher and must fit the signed column.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures control_fence_rule(fence, next)))]
pub fn next_control_fence(fence: u64) -> Option<u64> {
    if fence < i64::MAX as u64 {
        Some(fence + 1)
    } else {
        None
    }
}

// Rule — A Start reserves for the purge that follows it. A Restart reserves for its rollback, and an open rollback goes before a finished one.
#[cfg_attr(verus_keep_ghost, verus_spec(reservation => ensures control_reservation_rule(previous, purge, rollback, finished, reservation)))]
pub fn reservation_of<T>(
    previous: MajorOpKind,
    purge: Option<T>,
    rollback: Option<T>,
    finished: Option<T>,
) -> Option<T> {
    match previous {
        MajorOpKind::StartAgent => purge,
        MajorOpKind::RestartAgent => match rollback {
            Some(open) => Some(open),
            None => finished,
        },
        _ => None,
    }
}

// Rule — A control goes above the fence that its predecessor reserved. A reservation of this predecessor without a usable fence refuses it.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures reserved_successor_rule(stored, operation, previous, successor, fence)))]
pub fn reserved_successor(
    stored: StoredReservation<'_>,
    operation: &str,
    previous: u64,
    successor: u64,
) -> Option<u64> {
    let (named, fence) = match stored {
        StoredReservation::Absent => return Some(successor),
        StoredReservation::Unreadable => return None,
        StoredReservation::Named { operation, fence } => (operation, fence),
    };
    let own = match named {
        Some(named) => named == operation,
        None => false,
    };
    if !own {
        return Some(successor);
    }
    match fence {
        Some(fence) if fence > 0 => {
            let reserved = fence as u64;
            let held = if reserved > previous {
                reserved
            } else {
                previous
            };
            next_control_fence(held)
        }
        _ => None,
    }
}

// Rule — A proved log keeps the publication only when it ends with the same last entry, or is as empty.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] same.requires((left, right)),
        crate::rules::answers_once_each(same),
    ensures proved_tail_rule(proved, observed, same, kept),
))]
pub fn proved_tail_kept<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    proved: Option<Option<&'a T>>,
    observed: Option<&'a T>,
    same: F,
) -> bool {
    match (proved, observed) {
        (Some(Some(stored)), Some(observed)) => same(stored, observed),
        (Some(None), None) => true,
        _ => false,
    }
}
