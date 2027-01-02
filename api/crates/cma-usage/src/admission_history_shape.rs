//! Full retained-history length, head identity, and adjacent change continuity.

use crate::admission::AdmissionCeilings;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_history_shape_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoryLink<'a> {
    pub revision: u64,
    pub old: &'a AdmissionCeilings,
    pub new: &'a AdmissionCeilings,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures admission_history_policy_rule(left, right, equal)))]
pub fn admission_history_policy(left: &AdmissionCeilings, right: &AdmissionCeilings) -> bool {
    left.registrations == right.registrations
        && left.retained_homes == right.retained_homes
        && left.active_sessions == right.active_sessions
        && left.owner_active_sessions == right.owner_active_sessions
        && left.existing_reserve.retained_homes == right.existing_reserve.retained_homes
        && left.existing_reserve.active_sessions == right.existing_reserve.active_sessions
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches_head => ensures admission_history_head_rule(
    revision, cap, length, newest_matches, matches_head
)))]
pub fn admission_history_head(
    revision: u64,
    cap: usize,
    length: usize,
    newest_matches: bool,
) -> bool {
    length == revision.min(cap as u64) as usize && newest_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(linked => ensures admission_history_link_rule(later, earlier, linked)))]
pub fn admission_history_link(later: &HistoryLink<'_>, earlier: &HistoryLink<'_>) -> bool {
    earlier.revision.checked_add(1) == Some(later.revision)
        && admission_history_policy(later.old, earlier.new)
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures admission_history_chain_rule(
    revision, cap, newest_matches, links@, complete
)))]
pub fn admission_history_chain(
    revision: u64,
    cap: usize,
    newest_matches: bool,
    links: &[HistoryLink<'_>],
) -> bool {
    if !admission_history_head(revision, cap, links.len(), newest_matches) {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index, index <= links.len() || links.len() == 0,
            forall |i: int| 1 <= i < index && i < links.len()
                ==> #[trigger] admission_history_link_rule(&links@[i - 1], &links@[i], true),
        decreases links.len() - index
    ))]
    while index < links.len() {
        if !admission_history_link(&links[index - 1], &links[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!admission_history_link_rule(&links@[index as int - 1], &links@[index as int], true));
            }
            return false;
        }
        index += 1;
    }
    true
}
