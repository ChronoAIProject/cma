//! Which stored rows confirm one worker publication.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The stored Agent must be exactly the published one, except for an adopted publication, which its own record confirms.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures work_receipt_agent_rule(adopted, same, confirmed)))]
pub fn agent_confirmed(adopted: bool, same: bool) -> bool {
    adopted || same
}

// Rule — The Worktree is compared only for a publication that was not adopted.
#[cfg_attr(verus_keep_ghost, verus_spec(compared => ensures work_receipt_worktree_rule(adopted, worktree, compared)))]
pub fn worktree_to_confirm<T>(adopted: bool, worktree: Option<T>) -> Option<T> {
    if adopted {
        None
    } else {
        worktree
    }
}

// Rule — The last published entry stands at the position of the published Agent. Without an entry there is nothing to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(reaches => ensures work_receipt_tail_rule(tail, last, reaches)))]
pub fn tail_reaches(tail: Option<u64>, last: u64) -> bool {
    match tail {
        Some(tail) => tail == last,
        None => true,
    }
}

// Rule — A recorded publication belongs to the receipt only with the same Agent and the same entries.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures work_receipt_record_rule(agent, logs, same)))]
pub fn recorded_result(agent: bool, logs: bool) -> bool {
    agent && logs
}

/// One stored entry beside the published ones.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishedStep {
    Earlier,
    Published,
    Changed,
}

// Rule — Entries before the first published one are passed. From there on each stored entry must be exactly the next published one, and no other entry may follow.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires forall |left: &'a E, right: &'a E| #[trigger] equal.requires((left, right)),
        expected matches Some(expected) ==> crate::rules::single_answer(equal, (entry, expected)),
    ensures work_receipt_step_rule(first, seq, entry, expected, equal, step),
))]
pub fn published_step<'a, E, F: Fn(&'a E, &'a E) -> bool>(
    first: Option<u64>,
    seq: u64,
    entry: &'a E,
    expected: Option<&'a E>,
    equal: F,
) -> PublishedStep {
    let reached = match first {
        Some(first) => seq >= first,
        None => false,
    };
    if !reached {
        return PublishedStep::Earlier;
    }
    match expected {
        Some(expected) => {
            if equal(entry, expected) {
                PublishedStep::Published
            } else {
                PublishedStep::Changed
            }
        }
        None => PublishedStep::Changed,
    }
}

// Rule — The log is confirmed only after every published entry was found.
#[cfg_attr(verus_keep_ghost, verus_spec(whole => ensures work_receipt_log_rule(read, published, whole)))]
pub fn log_whole(read: usize, published: usize) -> bool {
    read == published
}

// Rule — A published event must be stored. A publication without an event needs none.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures work_receipt_event_rule(published, stored, confirmed)))]
pub fn event_confirmed(published: bool, stored: bool) -> bool {
    !published || stored
}
