//! Decide the counters, the insert errors and the replayed input of an Agent admission.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What an insert of the admission writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertTarget {
    Aggregate,
    Agent,
    Log,
}

/// How the admission reports a failed insert.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertRefusal {
    Duplicate,
    AgentDuplicate,
    SequenceConflict,
    Driver,
}

/// Another artifact stands at the place of the expected one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OtherArtifact;

/// The purpose of a first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptPurpose {
    Setup,
    Task,
}

/// What a first message says about itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstInput<'a> {
    pub purpose: Option<PromptPurpose>,
    pub payload: &'a str,
}

/// The first input of a replayed request beside what the admission kept.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReplayInput<'a> {
    /// Whether the recorded evidence equals the request, when it was recorded.
    pub recorded: Option<bool>,
    pub requested: Option<FirstInput<'a>>,
    pub retained: Option<FirstInput<'a>>,
}

// Rule — An admission takes the next Worktree number and the next revision together, or neither when one counter is used up.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_workspace_rule(number, revision, result)))]
pub fn workspace_successor(number: u64, revision: u64) -> Option<(u64, u64)> {
    match (number.checked_add(1), revision.checked_add(1)) {
        (Some(number), Some(revision)) => Some((number, revision)),
        _ => None,
    }
}

// Rule — A duplicate key names what was inserted, but a log insert whose commit is unknown stays a driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_insert_rule(target, unresolved, duplicate, result)))]
pub fn insert_refusal(target: InsertTarget, unresolved: bool, duplicate: bool) -> InsertRefusal {
    if !duplicate {
        return InsertRefusal::Driver;
    }
    match target {
        InsertTarget::Aggregate => InsertRefusal::Duplicate,
        InsertTarget::Agent => InsertRefusal::AgentDuplicate,
        InsertTarget::Log if unresolved => InsertRefusal::Driver,
        InsertTarget::Log => InsertRefusal::SequenceConflict,
    }
}

// Rule — An artifact counts only when it is exactly the expected one, a missing one does not count, and another one is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        actual matches Some(stored) ==> crate::rules::single_answer(equal, (stored, expected)),
    ensures exact_artifact_rule(actual, expected, equal, result),
))]
pub fn exact_artifact<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    actual: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> Result<bool, OtherArtifact> {
    match actual {
        None => Ok(false),
        Some(actual) => {
            if equal(actual, expected) {
                Ok(true)
            } else {
                Err(OtherArtifact)
            }
        }
    }
}

// Rule — A replay carries the admitted input: the recorded evidence decides alone, and without it a requested message needs a kept one of the same purpose and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_replay_input_rule(input, result)))]
pub fn replay_input_matches(input: ReplayInput<'_>) -> bool {
    if let Some(equal) = input.recorded {
        return equal;
    }
    match (input.requested, input.retained) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(requested), Some(retained)) => {
            let same_purpose = match (requested.purpose, retained.purpose) {
                (None, None) => true,
                (Some(PromptPurpose::Setup), Some(PromptPurpose::Setup)) => true,
                (Some(PromptPurpose::Task), Some(PromptPurpose::Task)) => true,
                _ => false,
            };
            same_purpose && requested.payload == retained.payload
        }
    }
}

// Rule — Evidence is read at the snapshot exactly when the session has a snapshot time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_snapshot_rule(time, result)))]
pub fn session_reads_snapshot(time: Option<(u32, u32)>) -> bool {
    time.is_some()
}
