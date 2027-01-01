//! What one recorder attempt and its terminal commit report.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_log_codec::turn::LogEvent;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The refusals of a recorder that its observations tell apart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordRefusal {
    Unavailable,
    StaleGeneration,
    Capacity,
    TargetChanged,
    Other,
}

/// Which known refusal the recorder returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RefusalEvidence {
    pub unavailable: bool,
    pub stale_generation: bool,
    pub capacity: bool,
    pub target_changed: bool,
}

/// Rule — Name the known refusal. Any other refusal stays `Other`.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_refusal_rule(seen, result)))]
pub fn record_refusal(seen: RefusalEvidence) -> RecordRefusal {
    if seen.unavailable {
        RecordRefusal::Unavailable
    } else if seen.stale_generation {
        RecordRefusal::StaleGeneration
    } else if seen.capacity {
        RecordRefusal::Capacity
    } else if seen.target_changed {
        RecordRefusal::TargetChanged
    } else {
        RecordRefusal::Other
    }
}

/// Rule — A recorded attempt and three known refusals keep their own label. The rest share one.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures attempt_name_rule(refusal, name)))]
pub fn attempt_name(refusal: Option<RecordRefusal>) -> &'static str {
    match refusal {
        None => "recorded",
        Some(RecordRefusal::Unavailable) => "unavailable",
        Some(RecordRefusal::StaleGeneration) => "stale_generation",
        Some(RecordRefusal::Capacity) => "capacity",
        Some(RecordRefusal::TargetChanged) | Some(RecordRefusal::Other) => "rejected",
    }
}

/// The caller's own names for the results of a terminal commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TerminalOutcomes<T> {
    pub recorded: T,
    pub unknown_commit: T,
    pub unavailable: T,
    pub owner_changed: T,
    pub target_changed: T,
    pub aborted: T,
}

/// Rule — A stale generation is a changed owner. Capacity and unknown refusals abort.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_outcome_rule(refusal, names, result)))]
pub fn refusal_outcome<T>(refusal: RecordRefusal, names: TerminalOutcomes<T>) -> T {
    match refusal {
        RecordRefusal::Unavailable => names.unavailable,
        RecordRefusal::StaleGeneration => names.owner_changed,
        RecordRefusal::TargetChanged => names.target_changed,
        RecordRefusal::Capacity | RecordRefusal::Other => names.aborted,
    }
}

/// Rule — A closed turn is recorded. An unavailable store keeps an earlier unknown commit visible.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures terminal_outcome_rule(closed, refusal, unknown_commit, names, result),
))]
pub fn terminal_outcome<T>(
    closed: bool,
    refusal: Option<RecordRefusal>,
    unknown_commit: bool,
    names: TerminalOutcomes<T>,
) -> T {
    if closed {
        return names.recorded;
    }
    match refusal {
        None => names.target_changed,
        Some(RecordRefusal::Unavailable) if unknown_commit => names.unknown_commit,
        Some(refusal) => refusal_outcome(refusal, names),
    }
}

/// Rule — A retry after an unknown commit stays unknown. Any other retry was unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_outcome_rule(unknown_commit, names, result)))]
pub fn retry_outcome<T>(unknown_commit: bool, names: TerminalOutcomes<T>) -> T {
    if unknown_commit {
        names.unknown_commit
    } else {
        names.unavailable
    }
}

/// The retries of one observed terminal commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetryRecord {
    pub count: u16,
    pub unknown_commit: bool,
}

/// Rule — Count every retry up to the limit and never forget an unknown commit.
#[cfg_attr(verus_keep_ghost, verus_spec(after => ensures retry_record_rule(before, unknown_commit, after)))]
pub fn record_retry(before: RetryRecord, unknown_commit: bool) -> RetryRecord {
    RetryRecord {
        count: before.count.saturating_add(1),
        unknown_commit: before.unknown_commit || unknown_commit,
    }
}

/// Rule — Keep the first value when it is known, otherwise take the second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_known_rule(first, second, result)))]
pub fn first_known<T>(first: Option<T>, second: Option<T>) -> Option<T> {
    match first {
        Some(first) => Some(first),
        None => second,
    }
}

/// Rule — Publish a confirmation time only for a commit that closed its turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_confirmation_rule(closed, confirmed, result)))]
pub fn published_confirmation<T>(closed: bool, confirmed: Option<T>) -> Option<T> {
    if closed {
        confirmed
    } else {
        None
    }
}

/// Rule — Observe an update only with an active observer and a terminal identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_update_rule(observer, identity, result)))]
pub fn observed_update<O, I>(observer: Option<O>, identity: Option<I>) -> Option<(O, I)> {
    match (observer, identity) {
        (Some(observer), Some(identity)) => Some((observer, identity)),
        _ => None,
    }
}

/// Rule — Only a closed turn has a closing entry, which is the first event that ends a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closing_entry_rule(turn_closed, events@, result)))]
pub fn closing_entry(turn_closed: bool, events: &[LogEvent]) -> Option<(usize, u64)> {
    if !turn_closed {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            turn_closed,
            index <= events.len(),
            forall |i: int| 0 <= i < index ==> ended_turn(events@[i]) is None,
        decreases events.len() - index,
    ))]
    while index < events.len() {
        match events[index] {
            LogEvent::TurnCompleted(turn) => return Some((index, turn)),
            LogEvent::TurnInterrupted(turn) => return Some((index, turn)),
            LogEvent::TurnFailed(turn) => return Some((index, turn)),
            _ => {}
        }
        index += 1;
    }
    None
}
