use cma_usage::{
    admission::{AdmissionCeilings, ExistingReserve},
    admission_history_shape::*,
};
use vstd::prelude::*;

verus! {

pub fn changing_only_owner_ceiling_breaks_the_adjacent_policy_match() {
    let original = AdmissionCeilings {
        registrations: Some(4),
        retained_homes: Some(8),
        active_sessions: None,
        owner_active_sessions: Some(2),
        existing_reserve: ExistingReserve { retained_homes: Some(1), active_sessions: None },
    };
    let different = AdmissionCeilings {
        registrations: Some(4),
        retained_homes: Some(8),
        active_sessions: None,
        owner_active_sessions: Some(3),
        existing_reserve: ExistingReserve { retained_homes: Some(1), active_sessions: None },
    };
    let same = admission_history_policy(&original, &original);
    let changed = admission_history_policy(&original, &different);
    assert(same && !changed); // checks admission_history_policy_rule as admission_history_policy with admission_history_shape_client::changing_only_owner_ceiling_breaks_the_adjacent_policy_match in admission_history_boundary::admission_history_requires_the_exact_head_and_every_adjacent_change
}

pub fn the_head_requires_the_exact_capped_length_and_canonical_record() {
    let empty = admission_history_head(0, 20, 0, true);
    let full = admission_history_head(25, 20, 20, true);
    let short = admission_history_head(25, 20, 19, true);
    let foreign = admission_history_head(25, 20, 20, false);
    assert(empty && full && !short && !foreign); // checks admission_history_head_rule as admission_history_head with admission_history_shape_client::the_head_requires_the_exact_capped_length_and_canonical_record in admission_history_boundary::admission_history_requires_the_exact_head_and_every_adjacent_change
}

pub fn a_revision_link_refuses_gaps_and_unsigned_wraparound() {
    let limits = AdmissionCeilings {
        registrations: None,
        retained_homes: None,
        active_sessions: None,
        owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: None, active_sessions: None },
    };
    let latest = HistoryLink { revision: 8, old: &limits, new: &limits };
    let prior = HistoryLink { revision: 7, old: &limits, new: &limits };
    let older = HistoryLink { revision: 6, old: &limits, new: &limits };
    let max = HistoryLink { revision: u64::MAX, old: &limits, new: &limits };
    let zero = HistoryLink { revision: 0, old: &limits, new: &limits };
    let valid = admission_history_link(&latest, &prior);
    let gap = admission_history_link(&latest, &older);
    let wrapped = admission_history_link(&zero, &max);
    assert(valid && !gap && !wrapped); // checks admission_history_link_rule as admission_history_link with admission_history_shape_client::a_revision_link_refuses_gaps_and_unsigned_wraparound in admission_history_boundary::admission_history_requires_the_exact_head_and_every_adjacent_change
}

pub fn a_gap_after_the_first_pair_refuses_the_whole_history() {
    let limits = AdmissionCeilings {
        registrations: None,
        retained_homes: None,
        active_sessions: None,
        owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: None, active_sessions: None },
    };
    let mut complete_links = Vec::new();
    complete_links.push(HistoryLink { revision: 8, old: &limits, new: &limits });
    complete_links.push(HistoryLink { revision: 7, old: &limits, new: &limits });
    complete_links.push(HistoryLink { revision: 6, old: &limits, new: &limits });
    let mut gap_links = Vec::new();
    gap_links.push(HistoryLink { revision: 8, old: &limits, new: &limits });
    gap_links.push(HistoryLink { revision: 7, old: &limits, new: &limits });
    gap_links.push(HistoryLink { revision: 5, old: &limits, new: &limits });

    let complete_slice = complete_links.as_slice();
    let gap_slice = gap_links.as_slice();
    assert(admission_history_link_rule(&complete_slice@[0], &complete_slice@[1], true));
    assert(admission_history_link_rule(&complete_slice@[1], &complete_slice@[2], true));
    assert forall |i: int| 1 <= i < complete_slice@.len() implies
        #[trigger] admission_history_link_rule(&complete_slice@[i - 1], &complete_slice@[i], true) by {
        if i == 1 {
            assert(admission_history_link_rule(&complete_slice@[0], &complete_slice@[1], true));
        } else {
            assert(i == 2);
            assert(admission_history_link_rule(&complete_slice@[1], &complete_slice@[2], true));
        }
    }
    assert(1 <= 2 < gap_slice@.len());
    assert(!admission_history_link_rule(&gap_slice@[1], &gap_slice@[2], true));
    let complete = admission_history_chain(8, 3, true, complete_slice);
    let gap = admission_history_chain(8, 3, true, gap_slice);
    let wrong_head = admission_history_chain(8, 3, false, complete_slice);
    let short = admission_history_chain(8, 4, true, complete_slice);
    assert(!gap) by {
        if gap {
            assert forall |i: int| 1 <= i < gap_slice@.len() implies
                #[trigger] admission_history_link_rule(&gap_slice@[i - 1], &gap_slice@[i], true) by {}
            assert(admission_history_link_rule(&gap_slice@[2int - 1], &gap_slice@[2int], true));
        }
    }
    assert(complete && !gap && !wrong_head && !short); // checks admission_history_chain_rule as admission_history_chain with admission_history_shape_client::a_gap_after_the_first_pair_refuses_the_whole_history in admission_history_boundary::admission_history_requires_the_exact_head_and_every_adjacent_change
}

}
