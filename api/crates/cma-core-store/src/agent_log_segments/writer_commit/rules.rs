//! What one publication may change, and with which permission.
use crate::{
    agent_log_segments::{
        capture_point_context::PointFormat,
        writer_plan::{
            capacity::AppendCapacity,
            rollover::{RolloverPermission, SourceFormat},
        },
    },
    agent_log_storage::publication_admission::rules::AdmissionKind,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored value is exactly the expected one. An absent value never is.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        stored matches Some(stored) ==> crate::rules::single_answer(equal, (stored, expected)),
    ensures publication_exact_value_rule(stored, expected, equal, same),
))]
pub fn stored_exactly<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> bool {
    match stored {
        Some(stored) => equal(stored, expected),
        None => false,
    }
}

/// What an Agent keeps for its whole life.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Lineage<'a> {
    pub id: &'a str,
    pub incarnation: &'a str,
    pub fingerprint: &'a str,
    pub worktree: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
}

/// What an Agent keeps for its whole life.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures publication_lineage_rule(current, next, same)))]
pub fn same_lineage(current: &Lineage<'_>, next: &Lineage<'_>) -> bool {
    current.id == next.id
        && current.incarnation == next.incarnation
        && current.fingerprint == next.fingerprint
        && current.worktree == next.worktree
        && current.owner == next.owner
        && current.sandbox == next.sandbox
        && current.workspace == next.workspace
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentPosition {
    pub revision: u64,
    pub last: u64,
}

/// The incarnation and the runtime generations that the capture proved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CapturedBasis<'a> {
    pub incarnation: &'a str,
    pub projected: (u64, u64),
    pub generations: (u64, u64),
}

/// The next Agent continues exactly the captured one by the supplied entries.
/// `times` has the time of every entry in order.
#[cfg_attr(verus_keep_ghost, verus_spec(continues =>
    requires forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, agents),
    ensures publication_basis_rule(agents, equal, current, next, positions, captured, times@, recorded, continues),
))]
#[allow(clippy::too_many_arguments)]
pub fn publication_continues<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    agents: (&'a A, &'a A),
    equal: F,
    current: &Lineage<'_>,
    next: &Lineage<'_>,
    positions: (AgentPosition, AgentPosition),
    captured: &CapturedBasis<'_>,
    times: &[&str],
    recorded: &str,
) -> bool {
    let (before, after) = positions;
    if !equal(agents.0, agents.1)
        || !same_lineage(current, next)
        || current.incarnation != captured.incarnation
        || after.revision < before.revision
        || before.last.checked_add(times.len() as u64) != Some(after.last)
        || captured.projected.0 != captured.generations.0
        || captured.projected.1 != captured.generations.1
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> (#[trigger] times@[i])@ == recorded@,
    ))]
    for index in 0..times.len() {
        if times[index] != recorded {
            return false;
        }
    }
    true
}

/// The publication starts from the format that was captured.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures publication_source_format_rule(format, source)))]
pub fn publication_source(format: PointFormat) -> SourceFormat {
    match format {
        PointFormat::Legacy => SourceFormat::Legacy,
        PointFormat::Segmented => SourceFormat::Segmented,
    }
}

/// Only a legacy log is adopted, and it is never published without its adoption.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures publication_adoption_rule(format, adoption, fits)))]
pub fn adoption_fits<T>(format: PointFormat, adoption: Option<&T>) -> bool {
    match format {
        PointFormat::Legacy => adoption.is_some(),
        PointFormat::Segmented => adoption.is_none(),
    }
}

/// Only a normal publication on an adopted log asks for a rollover admission.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures publication_rollover_request_rule(adoption, capacity, asks)))]
pub fn asks_rollover<T>(adoption: Option<&T>, capacity: AppendCapacity) -> bool {
    adoption.is_none() && matches!(capacity, AppendCapacity::Normal)
}

/// A rollover is admitted for a normal publication on an adopted log whose batch needs it.
#[cfg_attr(verus_keep_ghost, verus_spec(admits => ensures publication_rollover_admission_rule(adoption, capacity, needed, admits)))]
pub fn admits_rollover<T>(adoption: Option<&T>, capacity: AppendCapacity, needed: bool) -> bool {
    asks_rollover(adoption, capacity) && needed
}

/// What a storage recovery would change. Each pair is the current and the next value.
/// `status` is the next status and the name of the ready one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryChange<'a, C> {
    pub entries: usize,
    pub conversation: (&'a C, &'a C),
    pub worktree: (&'a str, &'a str),
    pub status: (&'a str, &'a str),
}

/// A storage recovery appends nothing, keeps the conversation and worktree and leaves its status.
#[cfg_attr(verus_keep_ghost, verus_spec(preserved =>
    requires forall |left: &'a C, right: &'a C| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, change.conversation),
    ensures publication_recovery_rule(change, equal, preserved),
))]
pub fn recovery_preserves<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    change: &RecoveryChange<'a, C>,
    equal: F,
) -> bool {
    change.entries == 0
        && change.worktree.0 == change.worktree.1
        && change.status.0 != change.status.1
        && equal(change.conversation.0, change.conversation.1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicationRoute {
    /// Publish the staged legacy source as the first segment.
    Adopt(RolloverPermission),
    /// Publish on the captured segmented head.
    Continue(RolloverPermission),
    Closed,
    Conflict,
    RecoveryChanged,
}

/// The stored admission alone gives the permission. A caller cannot name one.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    requires forall |left: &'a C, right: &'a C| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, change.conversation),
    ensures publication_route_rule(source, staged, admission, change, equal, route),
))]
pub fn publication_route<'a, P, C, F: Fn(&'a C, &'a C) -> bool>(
    source: SourceFormat,
    staged: Option<&P>,
    admission: Option<AdmissionKind>,
    change: &RecoveryChange<'a, C>,
    equal: F,
) -> PublicationRoute {
    match source {
        SourceFormat::Legacy => match admission {
            None => PublicationRoute::Closed,
            Some(AdmissionKind::Rollover) => PublicationRoute::Conflict,
            Some(AdmissionKind::Activation) => {
                if staged.is_none() {
                    PublicationRoute::Closed
                } else {
                    PublicationRoute::Adopt(RolloverPermission::Normal)
                }
            }
            Some(AdmissionKind::CapacityRecovery) => {
                if !recovery_preserves(change, equal) {
                    PublicationRoute::RecoveryChanged
                } else if staged.is_none() {
                    PublicationRoute::Closed
                } else {
                    PublicationRoute::Adopt(RolloverPermission::LegacyRecovery)
                }
            }
        },
        SourceFormat::Segmented => {
            if staged.is_some() {
                return PublicationRoute::Conflict;
            }
            match admission {
                None => PublicationRoute::Continue(RolloverPermission::Closed),
                Some(AdmissionKind::Rollover) => {
                    PublicationRoute::Continue(RolloverPermission::Normal)
                }
                Some(AdmissionKind::Activation) => PublicationRoute::Conflict,
                Some(AdmissionKind::CapacityRecovery) => {
                    if recovery_preserves(change, equal) {
                        PublicationRoute::Continue(RolloverPermission::SegmentedRecovery)
                    } else {
                        PublicationRoute::RecoveryChanged
                    }
                }
            }
        }
    }
}

/// Only an entry of the captured log has a stored source.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures publication_stored_source_rule(sequence, through, stored)))]
pub fn has_stored_source(sequence: u64, through: u64) -> bool {
    sequence <= through
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueuedSource {
    pub sequence: u64,
    pub consumed: Option<u64>,
}

/// A queued message starts one turn only. Absent evidence is not an open message.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures publication_queued_source_rule(requested, stored, open)))]
pub fn queued_source_open(requested: u64, stored: Option<QueuedSource>) -> bool {
    match stored {
        Some(stored) => stored.sequence == requested && stored.consumed.is_none(),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnSource {
    Active,
    Completed,
}

/// Which captured turn the evidence row must repeat.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures publication_turn_source_rule(sequence, active, completed, source),
))]
pub fn turn_source(
    sequence: u64,
    active: Option<u64>,
    completed: Option<u64>,
) -> Option<TurnSource> {
    if active == Some(sequence) {
        Some(TurnSource::Active)
    } else if completed == Some(sequence) {
        Some(TurnSource::Completed)
    } else {
        None
    }
}

/// Only a turn row repeats captured facts.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures publication_turn_kind_rule(kind, turn)))]
pub fn is_turn_row(kind: &str) -> bool {
    kind == "turn"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredTurn<'a, T> {
    Absent,
    Turn(&'a T),
    Other,
}

/// A captured turn is stored with exactly its facts. Any other turn is new and not stored.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        (captured, stored) matches (Some(captured), StoredTurn::Turn(stored)) ==> crate::rules::single_answer(equal, (captured, stored)),
    ensures publication_turn_evidence_rule(captured, stored, sequence, last, equal, current),
))]
pub fn turn_evidence_current<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    captured: Option<&'a T>,
    stored: StoredTurn<'a, T>,
    sequence: u64,
    last: i64,
    equal: F,
) -> bool {
    match (captured, stored) {
        (Some(captured), StoredTurn::Turn(stored)) => equal(captured, stored),
        (None, StoredTurn::Absent) => last >= 0 && sequence > last as u64,
        _ => false,
    }
}

/// The original refusal of a recovery that changes more than the storage, by the captured format.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures publication_recovery_refusal_rule(source, text)))]
pub fn recovery_refusal(source: SourceFormat) -> &'static str {
    match source {
        SourceFormat::Legacy => {
            "storage recovery must preserve conversation state and remain non-ready"
        }
        SourceFormat::Segmented => {
            "segmented storage recovery must preserve conversation state and remain non-ready"
        }
    }
}
