#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How a caller may observe the retained response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ResponseAccess {
    Exact { turn: Option<u64> },
    Capture { turn: Option<u64> },
    Bound { turn: u64, allow_advance: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ResponseScope {
    pub turn: Option<u64>,
    pub allow_advance: bool,
}

// Rule — Only a capture may accept an advanced head. A command-bound read keeps its own turn and the caller's permission.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures response_scope_rule(access, scope)))]
pub fn response_scope(access: ResponseAccess) -> ResponseScope {
    match access {
        ResponseAccess::Exact { turn } => ResponseScope {
            turn,
            allow_advance: false,
        },
        ResponseAccess::Capture { turn } => ResponseScope {
            turn,
            allow_advance: true,
        },
        ResponseAccess::Bound {
            turn,
            allow_advance,
        } => ResponseScope {
            turn: Some(turn),
            allow_advance,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReadOutcome {
    Bounded,
    Untrusted,
    Budget,
    Model,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadCounter {
    pub slot: usize,
    pub outcome: &'static str,
}

// Rule — Each outcome counts in its own slot and is reported under its existing label.
#[cfg_attr(verus_keep_ghost, verus_spec(counter => ensures read_counter_rule(outcome, counter)))]
pub fn read_counter(outcome: ReadOutcome) -> ReadCounter {
    let (slot, outcome) = match outcome {
        ReadOutcome::Bounded => (0, "bounded"),
        ReadOutcome::Untrusted => (1, "legacy_untrusted"),
        ReadOutcome::Budget => (2, "legacy_budget"),
        ReadOutcome::Model => (3, "legacy_model"),
        ReadOutcome::Failed => (4, "failed"),
    };
    ReadCounter { slot, outcome }
}

// Rule — A full counter keeps its last value.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures read_count_next_rule(count, next)))]
pub fn read_count_next(count: u64) -> u64 {
    count.saturating_add(1)
}
