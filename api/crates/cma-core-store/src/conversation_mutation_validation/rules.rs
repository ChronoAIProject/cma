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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Observed {
    pub cursor: Cursor,
    pub actual_last: u64,
    pub live: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Replacement {
    pub cursor: Cursor,
    pub live: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Input {
    pub time_valid: bool,
    pub generation: u64,
    pub events_present: bool,
    pub same_conversation: bool,
}

// Rule — A live append extends the exact observed head of the same conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_observation_rule(input, current, replacement, expected, candidate, result)))]
pub fn observed(
    input: Input,
    current: Observed,
    replacement: Replacement,
    expected: Cursor,
    candidate: Cursor,
) -> bool {
    input.time_valid
        && input.generation != 0
        && input.events_present
        && current.live
        && replacement.live
        && current.cursor.revision == expected.revision
        && replacement.cursor.revision == candidate.revision
        && current.cursor.last == expected.last
        && current.actual_last == expected.last
        && replacement.cursor.last == candidate.last
        && input.same_conversation
}

// Rule — Both persisted and proposed state must use the requested runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_generation_rule(request, current, replacement, result)))]
pub fn generation(request: u64, current: Option<u64>, replacement: Option<u64>) -> bool {
    current == Some(request) && replacement == Some(request)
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CurrentLineage<'a>(pub Lineage<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplacementLineage<'a>(pub Lineage<'a>);

// Rule — A conversation write keeps the Agent, owner, ancestry and original creation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_lineage_rule(current, replacement, result)))]
pub fn lineage(current: CurrentLineage<'_>, replacement: ReplacementLineage<'_>) -> bool {
    current.0.agent == replacement.0.agent
        && current.0.worktree == replacement.0.worktree
        && current.0.workspace == replacement.0.workspace
        && current.0.sandbox == replacement.0.sandbox
        && current.0.owner == replacement.0.owner
        && current.0.creation_identity == replacement.0.creation_identity
        && current.0.creation_fingerprint == replacement.0.creation_fingerprint
}
