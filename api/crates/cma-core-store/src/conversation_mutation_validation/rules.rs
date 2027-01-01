//! Which conversation append is exact, and which Agent values it must keep.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub revision: u64,
    pub last: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Advance {
    RevisionConflict,
    SequenceConflict,
    Candidate(Cursor),
}

// Rule — The next aggregate advances one revision and exactly the supplied event count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_advance_rule(expected, events, result)))]
pub fn advance(expected: Cursor, events: Option<u64>) -> Advance {
    let Some(events) = events else {
        return Advance::SequenceConflict;
    };
    let Some(revision) = expected.revision.checked_add(1) else {
        return Advance::RevisionConflict;
    };
    let Some(last) = expected.last.checked_add(events) else {
        return Advance::SequenceConflict;
    };
    Advance::Candidate(Cursor { revision, last })
}

// Rule — Two optional texts are the same when both are absent or both hold the same characters.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures mutation_text_rule(current, next, same)))]
pub fn same_text(current: Option<&str>, next: Option<&str>) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(current), Some(next)) => current == next,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Input {
    pub time_valid: bool,
    pub generation: u64,
    pub events: u64,
}

/// The Agent that was read, and the last sequence that its log really has.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Observed<'a> {
    pub cursor: Cursor,
    pub actual_last: u64,
    pub live: bool,
    pub conversation: Option<&'a str>,
}

/// The Agent that the append proposes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Replacement<'a> {
    pub cursor: Cursor,
    pub live: bool,
    pub conversation: Option<&'a str>,
}

// Rule — A live append with at least one event extends the exact observed head of the same conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_observation_rule(input, current, next, expected, candidate, result)))]
pub fn observed(
    input: Input,
    current: Observed<'_>,
    next: Replacement<'_>,
    expected: Cursor,
    candidate: Cursor,
) -> bool {
    input.time_valid
        && input.generation != 0
        && input.events != 0
        && current.live
        && next.live
        && current.cursor.revision == expected.revision
        && next.cursor.revision == candidate.revision
        && current.cursor.last == expected.last
        && current.actual_last == expected.last
        && next.cursor.last == candidate.last
        && same_text(current.conversation, next.conversation)
}

// Rule — Both the stored and the proposed Agent must use the requested runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_generation_rule(request, current, next, result)))]
pub fn generation(request: u64, current: Option<u64>, next: Option<u64>) -> bool {
    current == Some(request) && next == Some(request)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Lineage<'a> {
    pub agent: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub creation_identity: &'a str,
    pub creation_fingerprint: &'a str,
}

// Rule — A conversation write keeps the Agent, its owner, its ancestry and its original creation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_lineage_rule(current, next, result)))]
pub fn lineage(current: Lineage<'_>, next: Lineage<'_>) -> bool {
    current.agent == next.agent
        && current.worktree == next.worktree
        && current.workspace == next.workspace
        && current.sandbox == next.sandbox
        && current.owner == next.owner
        && current.creation_identity == next.creation_identity
        && current.creation_fingerprint == next.creation_fingerprint
}

/// The title and the times that other writers own.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct History<'a> {
    pub title: Option<&'a str>,
    pub created_at: &'a str,
    pub ready_at: Option<&'a str>,
    pub stopped_at: Option<&'a str>,
    pub deleted_at: Option<&'a str>,
}

// Rule — A conversation write keeps the title and the times of creation, readiness, stop and deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_history_rule(current, next, result)))]
pub fn history(current: History<'_>, next: History<'_>) -> bool {
    same_text(current.title, next.title)
        && current.created_at == next.created_at
        && same_text(current.ready_at, next.ready_at)
        && same_text(current.stopped_at, next.stopped_at)
        && same_text(current.deleted_at, next.deleted_at)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkChange {
    Same,
    /// The admission of exactly one skill installation.
    Install,
    Other,
}

/// Which of the remaining values are equal in both Agents.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetainedValues {
    pub profile: bool,
    pub capabilities: bool,
    pub failure: bool,
    pub requested_stop_reason: bool,
    pub stop_reason: bool,
    pub origin: bool,
    pub work: WorkChange,
}

// Rule — Equal work is unchanged. Only different work is compared with the admission of one skill installation.
#[cfg_attr(verus_keep_ghost, verus_spec(change =>
    requires mutation_work_one_answer(same, installs),
    ensures mutation_work_rule(same, installs, change)
))]
pub fn work_change(same: bool, installs: impl FnOnce() -> bool) -> WorkChange {
    if same {
        WorkChange::Same
    } else if installs() {
        WorkChange::Install
    } else {
        WorkChange::Other
    }
}

/// The observations of an append, in the order in which they are made.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationCheck {
    Position,
    Generation,
    Retained,
    Shape,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationStep {
    Check(MutationCheck),
    Accept,
    Refuse,
}

// Rule — Position, generation, retained values and shape are checked in this order. The first failure refuses the append, and only all four accept it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures mutation_step_rule(last, step)))]
pub fn mutation_step(last: Option<(MutationCheck, bool)>) -> MutationStep {
    match last {
        None => MutationStep::Check(MutationCheck::Position),
        Some((_, false)) => MutationStep::Refuse,
        Some((MutationCheck::Position, true)) => MutationStep::Check(MutationCheck::Generation),
        Some((MutationCheck::Generation, true)) => MutationStep::Check(MutationCheck::Retained),
        Some((MutationCheck::Retained, true)) => MutationStep::Check(MutationCheck::Shape),
        Some((MutationCheck::Shape, true)) => MutationStep::Accept,
    }
}

// Rule — A conversation write keeps every value that it does not own. Only the admission of one skill may change the work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_retained_rule(lineage, history, values, result)))]
pub fn retained(lineage: bool, history: bool, values: RetainedValues) -> bool {
    lineage
        && history
        && values.profile
        && values.capabilities
        && values.failure
        && values.requested_stop_reason
        && values.stop_reason
        && values.origin
        && !matches!(values.work, WorkChange::Other)
}
