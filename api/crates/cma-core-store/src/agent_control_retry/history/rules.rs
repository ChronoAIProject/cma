//! Decide how the history of a retried Stop or Delete is proved: from its kept summary or by a complete scan.
use crate::agent_log_storage::legacy_proof::rules::ProofResult;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The next step after the kept summary was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum KeptStep {
    /// The read answers the retry: a proved history, or its refusal.
    Answer,
    /// The stored end of the log is not the observed one.
    Moved,
    /// The kept summary proves nothing, so the whole log is read.
    Scan,
}

/// The result of a complete scan.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HistoryEnd<S> {
    Proved(S),
    /// The scan ended with another entry than the observed one.
    Moved,
    /// The entries do not match the Agent.
    Invalid,
}

// Rule — A proved summary answers only with the observed end; a missing or damaged one leads to the complete scan, and every other error is final.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retry_kept_step_rule(read, same_end, step)))]
pub fn kept_step(read: ProofResult, same_end: bool) -> KeptStep {
    match read {
        ProofResult::Proved if same_end => KeptStep::Answer,
        ProofResult::Proved => KeptStep::Moved,
        ProofResult::Unproved | ProofResult::Corrupt => KeptStep::Scan,
        ProofResult::Refused => KeptStep::Answer,
    }
}

// Rule — A scan is counted for the capacity only when a full log is expected, else for the publication.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures retry_scan_reason_rule(full, capacity, publication, reason)))]
pub fn scan_reason<C>(full: bool, capacity: C, publication: C) -> C {
    if full {
        capacity
    } else {
        publication
    }
}

// Rule — Only a scan with the observed end and a valid check of its entries proves the history.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures retry_history_end_rule(same_end, checked, end)))]
pub fn history_end<S>(same_end: bool, checked: Option<(S, bool)>) -> HistoryEnd<S> {
    match (same_end, checked) {
        (true, Some((semantic, true))) => HistoryEnd::Proved(semantic),
        (true, Some((_, false))) => HistoryEnd::Invalid,
        _ => HistoryEnd::Moved,
    }
}
