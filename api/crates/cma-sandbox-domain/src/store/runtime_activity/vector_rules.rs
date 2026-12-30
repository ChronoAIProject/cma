use serde::{Deserialize, Serialize};

use crate::binding::validation::valid_sha256;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("vector_rules_spec.rs");

pub type ActivityCounterValues = [Option<Option<u64>>; 11];

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum RuntimeActivityCounter {
    Desktop,
    CommandAdmission,
    ConversationAdmission,
    ConversationReopen,
    WorkspaceAdmission,
    OwnedWorkspaceAdmission,
    Maintenance,
    WorkNextFence,
    CommandLastOrder,
    CommandNextFence,
    LogProjectionThrough,
}

impl RuntimeActivityCounter {
    /// Every retained counter has one distinct slot.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_counter_index_rule(self, result)))]
    pub fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::CommandAdmission => 1,
            Self::ConversationAdmission => 2,
            Self::ConversationReopen => 3,
            Self::WorkspaceAdmission => 4,
            Self::OwnedWorkspaceAdmission => 5,
            Self::Maintenance => 6,
            Self::WorkNextFence => 7,
            Self::CommandLastOrder => 8,
            Self::CommandNextFence => 9,
            Self::LogProjectionThrough => 10,
        }
    }
}

/// Compare exact stamps and counter values. Counter absence differs from null and zero.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityRowObservation<'a> {
    pub id: &'a str,
    pub metadata_sha256: &'a str,
    pub revision: Option<u64>,
    pub last_seq: Option<u64>,
    pub counters: ActivityCounterValues,
    pub active: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_equality_rule(left, right, result)))]
pub fn activity_rows_match(left: &ActivityRowObservation<'_>, right: &ActivityRowObservation<'_>) -> bool {
    if left.id != right.id
        || left.metadata_sha256 != right.metadata_sha256
        || left.revision != right.revision
        || left.last_seq != right.last_seq
        || left.active != right.active
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.counters.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left.counters@[i] == right.counters@[i],
        decreases left.counters.len() - index,
    ))]
    while index < left.counters.len() {
        if left.counters[index] != right.counters[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Equal activity sequences have the same length and the same row at every position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires activity_comparisons_defined(left, right, equal),
    ensures activity_sequence_equality_rule(left, right, equal, result)
))]
pub fn activity_sequence_matches<'a, T>(
    left: &'a [T],
    right: &'a [T],
    equal: impl Fn((&'a T, &'a T)) -> bool,
) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), left.len() == right.len(),
            activity_comparisons_defined(left, right, equal),
            forall|i: int| 0 <= i < index
                ==> #[trigger] equal.ensures(((&left@[i], &right@[i]),), true),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        if !equal((&left[index], &right[index])) {
            return false;
        }
        index += 1;
    }
    true
}

/// Row identifiers may contain whitespace but must be nonempty and free of controls.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_rule(id, revision, result)))]
pub fn activity_row_identity_valid(id: &str, revision: Option<u64>) -> bool {
    !id.is_empty()
        && id.as_bytes().len() <= 512
        && id.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == row_scalar_allowed(scalar)))]
            |scalar: char| {
                // Unicode Cc has the stable ranges used by Rust core::char::is_control.
                let code = scalar as u32;
                code >= 32 && (code < 127 || code > 159)
            },
        )
        && !matches!(revision, Some(0))
}

/// A retained row needs a valid identity, revision and lowercase metadata digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_metadata_rule(id, revision, digest, result)))]
pub fn valid_activity_row_metadata(id: &str, revision: Option<u64>, digest: &str) -> bool {
    activity_row_identity_valid(id, revision) && valid_sha256(digest)
}

/// The Sandbox's own row must carry its ID and both version stamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_sandbox_row_rule(sandbox, recorded, revision, sequence, result)))]
pub fn activity_sandbox_row_matches(
    sandbox: &str,
    recorded: &str,
    revision: Option<u64>,
    sequence: Option<u64>,
) -> bool {
    sandbox == recorded && revision.is_some() && sequence.is_some()
}

/// A command lane or log row must belong to an Agent in the same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_agent_member_rule(agents, id, result)))]
pub fn activity_agent_member(agents: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] agents@[i])@ != id@,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        if agents[index] == id {
            return true;
        }
        index += 1;
    }
    false
}

/// The Agent's log has at most one matching head or tail. Zero may omit it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_log_rule(revision, sequence, rows, first, result)))]
pub fn activity_log_matches(
    revision: Option<u64>,
    sequence: Option<u64>,
    rows: usize,
    first: Option<Option<u64>>,
) -> bool {
    if revision.is_none() {
        return false;
    }
    match (sequence, rows, first) {
        (Some(0), 0, None) => true,
        (Some(expected), 1, Some(Some(actual))) => expected == actual,
        _ => false,
    }
}
