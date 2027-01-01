//! How an older Agent log is read for one command, and what its entries prove.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The dispatch of one command beside the end of the stored log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DispatchPlace {
    pub message: bool,
    pub first_message: bool,
    pub operation: u64,
    pub turn: u64,
    pub last_seq: u64,
}

/// What this transaction has just published for the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedLog {
    pub segmented: bool,
    pub same_agent: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrefixStep {
    Whole,
    Prove,
    Suffix,
}

// Rule — Only a later message whose turn directly follows its dispatch inside the stored log may skip the entries before it. They must be published by this transaction or be proved; without a proof the whole log is read.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures log_prefix_rule(place, published, proven, step)))]
pub fn prefix_step(
    place: DispatchPlace,
    published: Option<PublishedLog>,
    proven: Option<bool>,
) -> PrefixStep {
    let adjacent = place.operation < u64::MAX && place.operation + 1 == place.turn;
    if !place.message || place.first_message || !adjacent || place.operation > place.last_seq {
        return PrefixStep::Whole;
    }
    if let Some(published) = published {
        if !published.segmented && published.same_agent {
            return PrefixStep::Suffix;
        }
    }
    match proven {
        None => PrefixStep::Prove,
        Some(true) => PrefixStep::Suffix,
        Some(false) => PrefixStep::Whole,
    }
}

/// The delivery states that decide about a dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryState {
    DispatchFenced,
    ExecutionObserved,
    Other,
}

/// The change of a delivery that one log entry records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Delivery<'a> {
    pub operation: u64,
    /// The wire tag of the operation kind.
    pub kind: &'a str,
    pub state: DeliveryState,
}

/// The turn that one log entry starts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnStart<'a> {
    pub turn: u64,
    pub origin: Option<&'a str>,
}

/// One log entry as it is compared with a dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EvidenceEntry<'a> {
    pub sequence: u64,
    pub appended_at: &'a str,
    pub delivery: Option<Delivery<'a>>,
    pub turn_start: Option<TurnStart<'a>>,
}

/// What the entries of one dispatch must name. Only a message has an origin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SentDispatch<'a> {
    pub operation: u64,
    pub turn: u64,
    pub fenced_at: &'a str,
    pub kind: &'a str,
    pub origin: Option<&'a str>,
}

// Rule — An entry contradicts a dispatch when the place of the dispatch holds anything but its own fence, with the same operation, kind and time. The place of the turn of a message must hold the start of that turn from its own origin.
#[cfg_attr(verus_keep_ghost, verus_spec(contradicts => ensures dispatch_contradiction_rule(entry, dispatch, contradicts)))]
pub fn entry_contradicts(entry: EvidenceEntry<'_>, dispatch: SentDispatch<'_>) -> bool {
    let own_dispatch = match entry.delivery {
        Some(delivery) => {
            entry.appended_at == dispatch.fenced_at
                && delivery.operation == entry.sequence
                && delivery.kind == dispatch.kind
                && matches!(delivery.state, DeliveryState::DispatchFenced)
        }
        None => false,
    };
    let own_turn = match (dispatch.origin, entry.turn_start) {
        (None, _) => true,
        (Some(origin), Some(start)) => {
            start.turn == entry.sequence
                && match start.origin {
                    Some(stored) => stored == origin,
                    None => false,
                }
        }
        (Some(_), None) => false,
    };
    (entry.sequence == dispatch.operation && !own_dispatch)
        || (entry.sequence == dispatch.turn && !own_turn)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldStep {
    Skip,
    Contradict,
    Observe,
}

// Rule — The first contradiction is kept and ends the fold. Entries after an unusable one are still compared with the dispatch, but not folded.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures evidence_fold_step_rule(contradicted, unusable, contradicts, step)))]
pub fn fold_step(contradicted: bool, unusable: bool, contradicts: bool) -> FoldStep {
    if contradicted {
        FoldStep::Skip
    } else if contradicts {
        FoldStep::Contradict
    } else if unusable {
        FoldStep::Skip
    } else {
        FoldStep::Observe
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldOutcome {
    Contradiction(u64),
    Unreadable,
    Evidence,
}

// Rule — A contradiction is reported with its sequence before an unusable entry, and only a fold without both is evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures evidence_fold_outcome_rule(contradiction, unusable, outcome)))]
pub fn fold_outcome(contradiction: Option<u64>, unusable: bool) -> FoldOutcome {
    match contradiction {
        Some(sequence) => FoldOutcome::Contradiction(sequence),
        None if unusable => FoldOutcome::Unreadable,
        None => FoldOutcome::Evidence,
    }
}

// Rule — The entries after a proven prefix must fill their interval in order, without a gap, an extra entry or an early end.
#[cfg_attr(verus_keep_ghost, verus_spec(continues => ensures log_suffix_rule(expected, found, continues)))]
pub fn suffix_continues(expected: Option<u64>, found: Option<u64>) -> bool {
    match (expected, found) {
        (Some(expected), Some(found)) => expected == found,
        (None, None) => true,
        _ => false,
    }
}

/// Why the log store refused a read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogFailure {
    Capacity,
    NotFound,
    Gap,
    Conflict,
    Corrupt,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceFailure {
    CapacityBlock,
    MissingBlock,
    UnreadableBlock,
    Conflict,
    Unavailable,
}

// Rule — A refusal that a retry cannot change blocks the command under its own reason. A gap is missing history when the whole log was read at a fixed head, and a concurrent change otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_failure_rule(failure, whole_log, result)))]
pub fn evidence_failure(failure: LogFailure, whole_log: bool) -> EvidenceFailure {
    match failure {
        LogFailure::Capacity => EvidenceFailure::CapacityBlock,
        LogFailure::NotFound => EvidenceFailure::MissingBlock,
        LogFailure::Gap if whole_log => EvidenceFailure::MissingBlock,
        LogFailure::Gap | LogFailure::Conflict => EvidenceFailure::Conflict,
        LogFailure::Corrupt => EvidenceFailure::UnreadableBlock,
        LogFailure::Other => EvidenceFailure::Unavailable,
    }
}

// Rule — A damaged command or entry blocks the command. Every other refusal is returned as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(blocks => ensures damaged_evidence_rule(corrupt, blocks)))]
pub fn damage_blocks(corrupt: bool) -> bool {
    corrupt
}
