//! Which turn earns a suggestion and which log rows support it.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The log interval of one finished turn: after `after`, up to `through`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuggestionTurn {
    pub after: u64,
    pub through: u64,
}

// Rule — Read the log behind a suggestion only when it is within the event limit.
#[cfg_attr(verus_keep_ghost, verus_spec(readable => ensures suggestion_range_rule(after, through, limit, readable)))]
pub fn suggestion_range_readable(after: u64, through: u64, limit: u64) -> bool {
    through <= after || through - after <= limit
}

// Rule — A suggestion needs an Agent and a Sandbox that both have a positive running generation.
#[cfg_attr(verus_keep_ghost, verus_spec(runs => ensures suggestion_lineage_rule(agent, parent, runs)))]
pub fn suggestion_lineage_runs(agent: Option<u64>, parent: Option<u64>) -> bool {
    match (agent, parent) {
        (Some(agent), Some(parent)) => agent != 0 && parent != 0,
        _ => false,
    }
}

// Rule — An allowed writer suggests only after a finished turn that has a start and stays below the event limit.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures suggestion_turn_rule(allowed, completed, limit, turn)))]
pub fn suggestion_turn(
    allowed: bool,
    completed: Option<(u64, u64)>,
    limit: u64,
) -> Option<SuggestionTurn> {
    let (started, ended) = completed?;
    let events = ended.saturating_sub(started);
    if !allowed || started == 0 || events >= limit {
        return None;
    }
    Some(SuggestionTurn {
        after: started - 1,
        through: ended,
    })
}

// Rule — Every row of an appended batch belongs to the Agent and follows the row before it without a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures suggestion_batch_step_rule(previous, sequence, same_agent, accepted)))]
pub fn suggestion_batch_step(previous: Option<u64>, sequence: u64, same_agent: bool) -> bool {
    match previous {
        None => same_agent,
        Some(previous) => same_agent && previous < u64::MAX && sequence == previous + 1,
    }
}

// Rule — An appended batch has rows and ends at the last sequence of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures suggestion_batch_end_rule(last, head, complete)))]
pub fn suggestion_batch_end(last: Option<u64>, head: u64) -> bool {
    match last {
        Some(sequence) => sequence == head,
        None => false,
    }
}

// Rule — An appended row inside the turn must be stored unchanged. A row outside the turn is not judged.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures suggestion_row_rule(sequence, turn, stored, accepted)))]
pub fn suggestion_row_accepted(sequence: u64, turn: SuggestionTurn, stored: bool) -> bool {
    sequence <= turn.after || sequence > turn.through || stored
}

// Rule — A read reports its own error. A driver error becomes the given error without private detail.
#[cfg_attr(verus_keep_ghost, verus_spec(reported => ensures suggestion_read_error_rule(observed, unavailable, reported)))]
pub fn suggestion_read_error<E, D>(observed: Result<E, D>, unavailable: E) -> E {
    match observed {
        Ok(error) => error,
        Err(_) => unavailable,
    }
}
