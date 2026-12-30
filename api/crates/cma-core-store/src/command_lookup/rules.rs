#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Lookup<'a> {
    Id(&'a str),
    ExternalEvent(&'a str),
    Admission { scope: &'a str, key_sha256: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Filter<'a> {
    pub primary: (&'static str, &'a str),
    pub secondary: Option<(&'static str, &'a str)>,
}

// Rule — Each read owns its exact stored key fields. Admission requires both scope and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_lookup_filter_rule(lookup, result)))]
pub fn filter_plan(lookup: Lookup<'_>) -> Filter<'_> {
    match lookup {
        Lookup::Id(id) => Filter {
            primary: ("_id", id),
            secondary: None,
        },
        Lookup::ExternalEvent(key) => Filter {
            primary: ("external_event_key", key),
            secondary: None,
        },
        Lookup::Admission { scope, key_sha256 } => Filter {
            primary: ("scope", scope),
            secondary: Some(("key_sha256", key_sha256)),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sidecar {
    Absent,
    Corrupt,
    Validate,
}

// Rule — A cutoff or current Stop recheck requires its originating cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_presence_rule(cancel, outcome, recheck, result)))]
pub fn cancellation_presence(cancel: bool, outcome: bool, recheck: bool) -> Sidecar {
    if cancel {
        Sidecar::Validate
    } else if outcome || recheck {
        Sidecar::Corrupt
    } else {
        Sidecar::Absent
    }
}

// Rule — Cancellation receipt coordinates must be positive signed BSON counters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_coordinate_rule(value, result)))]
pub fn positive_coordinate(value: Option<i64>) -> Option<u64> {
    match value {
        Some(value) if value > 0 => Some(value as u64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeField {
    Missing,
    Malformed,
    Document,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomePlan {
    Absent,
    Unexpected,
    Repair,
    Validate,
}

// Rule — A completed Stop requires a document. Other states cannot have a cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_outcome_plan_rule(completed, field, result)))]
pub fn outcome_plan(completed: bool, field: OutcomeField) -> OutcomePlan {
    match (completed, field) {
        (true, OutcomeField::Document) => OutcomePlan::Validate,
        (true, _) => OutcomePlan::Repair,
        (false, OutcomeField::Missing) => OutcomePlan::Absent,
        (false, _) => OutcomePlan::Unexpected,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CancelEvidence<'a> {
    pub interrupt: bool,
    pub turn: Option<u64>,
    pub deadline: Option<&'a str>,
    pub operation: Option<&'a str>,
    pub dispatch_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedCancel<'a> {
    pub turn: u64,
    pub deadline: &'a str,
    pub operation: &'a str,
    pub generation: u64,
}

// Rule — Only the interrupt's exact retained turn, deadline, operation and generation supply cancellation authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_authority_rule(expected, stored, result)))]
pub fn authority_matches(expected: ExpectedCancel<'_>, stored: CancelEvidence<'_>) -> bool {
    let (Some(deadline), Some(operation)) = (stored.deadline, stored.operation) else {
        return false;
    };
    stored.interrupt
        && expected.turn > 0
        && expected.generation > 0
        && stored.turn == Some(expected.turn)
        && deadline == expected.deadline
        && operation == expected.operation
        && (stored.dispatch_generation.is_none()
            || stored.dispatch_generation == Some(expected.generation))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OutcomeEvidence<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<u64>,
    pub cursor: Option<u64>,
    pub turn: Option<u64>,
    pub generation: Option<u64>,
    pub valid_time: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedCutoff<'a> {
    pub operation: &'a str,
    pub turn: u64,
    pub generation: u64,
    pub admitted: u64,
    pub dispatched: Option<u64>,
    pub observed: Option<u64>,
}

// Rule — The cutoff must advance past every retained point and name the original Stop authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancellation_cutoff_rule(expected, stored, result)))]
pub fn cutoff_matches(expected: ExpectedCutoff<'_>, stored: OutcomeEvidence<'_>) -> bool {
    let (Some(operation), Some(cursor), Some(fence)) =
        (stored.operation, stored.cursor, stored.fence)
    else {
        return false;
    };
    operation == expected.operation
        && fence > 0
        && cursor > expected.admitted
        && (expected.dispatched.is_none() || cursor > expected.dispatched.unwrap())
        && (expected.observed.is_none() || cursor > expected.observed.unwrap())
        && stored.turn == Some(expected.turn)
        && stored.generation == Some(expected.generation)
        && stored.valid_time
}
