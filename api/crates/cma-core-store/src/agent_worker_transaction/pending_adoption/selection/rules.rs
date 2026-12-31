//! Decide whether a publication adopts the log of its Agent, and what a stored witness still allows.
use crate::agent_capacity_recovery::observations::rules::{Outcome, Stage};
use crate::agent_log_segments::writer_plan::AppendCapacity;
use crate::agent_worker_transaction::adoption_witness::rules::State;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the witness of the Agent row means for the present publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredStep {
    /// The witness belongs to an earlier publication that is settled.
    Continue,
    /// The witness belongs to an earlier publication that this one has to replace.
    Replace,
    Restage,
    Replay,
    Refuse,
}

/// How a replay proves the Sandbox event of its publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventProof<K> {
    Absent,
    Stored(u64, K),
    Refused,
}

// Rule — Another publication is looked at only while its pending step holds a witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_concern_rule(publication, pending, marked, result)))]
pub fn concerns_adoption(publication: bool, pending: bool, marked: bool) -> bool {
    publication || (pending && marked)
}

// Rule — The witness of the same revision is replayed once published and staged again while admitted; an unsettled earlier one is replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_stored_step_rule(stored, expected, state, segmented, pending, result)))]
pub fn stored_step(
    stored: u64,
    expected: u64,
    state: State,
    segmented: bool,
    pending: bool,
) -> StoredStep {
    if stored == expected {
        return match state {
            State::Published => StoredStep::Replay,
            State::Admitted if !segmented => StoredStep::Restage,
            _ => StoredStep::Refuse,
        };
    }
    match state {
        State::Published => StoredStep::Continue,
        _ if pending => StoredStep::Replace,
        _ => StoredStep::Continue,
    }
}

// Rule — Only an adopting publication with the switch on replaces a witness that permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_takeover_rule(publication, enabled, permitted, result)))]
pub fn replacement_allowed(publication: bool, enabled: bool, permitted: bool) -> bool {
    publication && enabled && permitted
}

// Rule — A new adoption needs its observed parents, an unsegmented log, the switch and a pending step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_fresh_rule(publication, observed, segmented, enabled, pending, result)))]
pub fn fresh_adoption<P>(
    publication: bool,
    observed: Option<P>,
    segmented: bool,
    enabled: bool,
    pending: bool,
) -> Option<P> {
    if publication && !segmented && enabled && pending {
        observed
    } else {
        None
    }
}

// Rule — Without a new adoption a publication stays ordinary, unless it had a witness to replace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_ordinary_rule(replaced, result)))]
pub fn ordinary_continues<W>(replaced: Option<W>) -> bool {
    replaced.is_none()
}

// Rule — A published witness is replayed only with its recorded publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_replay_rule(recorded, result)))]
pub fn replay_recorded<R>(recorded: Option<R>) -> bool {
    recorded.is_some()
}

// Rule — The witness and the publication name a Sandbox event together or not at all.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_event_rule(sequence, event, result)))]
pub fn recorded_event<K>(sequence: Option<u64>, event: Option<K>) -> EventProof<K> {
    match (sequence, event) {
        (None, None) => EventProof::Absent,
        (Some(sequence), Some(event)) => EventProof::Stored(sequence, event),
        _ => EventProof::Refused,
    }
}

// Rule — Only a publication within the ordinary budget adopts a log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_capacity_rule(capacity, result)))]
pub fn ordinary_capacity(capacity: AppendCapacity) -> bool {
    matches!(capacity, AppendCapacity::Normal)
}

// Rule — A selection is counted as eligible, as skipped, or as blocked when it failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_count_rule(selected, result)))]
pub fn selection_count(selected: Option<bool>) -> (Stage, Outcome) {
    match selected {
        Some(true) => (Stage::Eligible, Outcome::Observed),
        Some(false) => (Stage::Skipped, Outcome::Observed),
        None => (Stage::Blocked, Outcome::Refused),
    }
}
