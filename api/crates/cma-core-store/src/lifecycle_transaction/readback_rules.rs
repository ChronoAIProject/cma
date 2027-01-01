//! Decide which recorded lifecycle effects are confirmed and which changes publish a segment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("readback_rules_spec.rs");

/// Rule — An effect is confirmed only when its row was found and equals the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures recorded_effect_confirmed_rule(found, confirmed)))]
pub fn recorded_effect_confirmed(found: Option<bool>) -> bool {
    match found {
        Some(equal) => equal,
        None => false,
    }
}

/// Rule — A recorded row is confirmed only when it was found and is the same.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires found is Some ==> crate::rules::answers_one_result_for(same, found->0, recorded),
    ensures recorded_row_confirmed_rule(found, recorded, same, confirmed)
))]
pub fn recorded_row_confirmed<T>(
    found: Option<T>,
    recorded: T,
    same: impl FnOnce(T, T) -> bool,
) -> bool {
    match found {
        Some(found) => same(found, recorded),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UntimedCommit;

/// Rule — An unknown commit is read back only at the operation time that the driver reported for it.
#[cfg_attr(verus_keep_ghost, verus_spec(time => ensures commit_readback_time_rule(reported, time)))]
pub fn commit_readback_time<T>(reported: Option<T>) -> Result<T, UntimedCommit> {
    match reported {
        Some(time) => Ok(time),
        None => Err(UntimedCommit),
    }
}

/// How many effects of each kind a receipt names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiptCounts {
    pub segments: usize,
    pub agents: usize,
    pub logs: usize,
    pub events: usize,
}

/// One effect of a receipt. The four lists are named by their position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptEffect {
    Sandbox,
    Children,
    Segment(usize),
    Agent(usize),
    Log(usize),
    Event(usize),
}

/// Rule — A receipt is compared in one order, and every effect in it exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires receipt_effect_recorded(counts, done),
    ensures next_receipt_effect_rule(counts, done, next)
))]
pub fn next_receipt_effect(counts: ReceiptCounts, done: ReceiptEffect) -> Option<ReceiptEffect> {
    if matches!(done, ReceiptEffect::Sandbox) {
        return Some(ReceiptEffect::Children);
    }
    let segment = match done {
        ReceiptEffect::Children => Some(0),
        ReceiptEffect::Segment(index) => Some(index + 1),
        _ => None,
    };
    if let Some(index) = segment {
        if index < counts.segments {
            return Some(ReceiptEffect::Segment(index));
        }
    }
    let agent = match done {
        ReceiptEffect::Children | ReceiptEffect::Segment(_) => Some(0),
        ReceiptEffect::Agent(index) => Some(index + 1),
        _ => None,
    };
    if let Some(index) = agent {
        if index < counts.agents {
            return Some(ReceiptEffect::Agent(index));
        }
    }
    let log = match done {
        ReceiptEffect::Event(_) => None,
        ReceiptEffect::Log(index) => Some(index + 1),
        _ => Some(0),
    };
    if let Some(index) = log {
        if index < counts.logs {
            return Some(ReceiptEffect::Log(index));
        }
    }
    let event = match done {
        ReceiptEffect::Event(index) => index + 1,
        _ => 0,
    };
    if event < counts.events {
        Some(ReceiptEffect::Event(event))
    } else {
        None
    }
}

/// Rule — The first record that is the wanted one is taken. Without one there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    requires forall|i: int| 0 <= i < records@.len() ==> crate::rules::answers_one_result_for(same, &#[trigger] records@[i], wanted),
    ensures first_match_rule(records, wanted, same, found)
))]
pub fn first_match<T, K>(
    records: &[T],
    wanted: &K,
    same: impl Fn(&T, &K) -> bool,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= records@.len(),
            forall|i: int| 0 <= i < records@.len() ==> crate::rules::answers_one_result_for(same, &#[trigger] records@[i], wanted),
            forall|i: int| 0 <= i < index ==> same.ensures((&#[trigger] records@[i], wanted), false),
        decreases records@.len() - index,
    ))]
    while index < records.len() {
        if same(&records[index], wanted) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentedChangeRoute<A, R> {
    Missing,
    Complete,
    Publish(A, R),
}

/// Rule — A changed Agent must be known and stored. It publishes here only when its stored row is segmented.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures segmented_change_rule(known, stored, route)))]
pub fn segmented_change<A, R>(
    known: Option<A>,
    stored: Option<(R, bool)>,
) -> SegmentedChangeRoute<A, R> {
    match (known, stored) {
        (Some(agent), Some((row, true))) => SegmentedChangeRoute::Publish(agent, row),
        (Some(_), Some((_, false))) => SegmentedChangeRoute::Complete,
        _ => SegmentedChangeRoute::Missing,
    }
}

/// Rule — An Agent publishes once in one transaction. A receipt that replaces another one is a second publication.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_publication_rule(replaced, first)))]
pub fn first_publication<T>(replaced: Option<T>) -> bool {
    replaced.is_none()
}
