use cma_core_store::agent_log_segments::capture_point_rules::{admissible_point_sequence, permits_point_sequences};
use vstd::prelude::*;

verus! {

pub fn points_stay_ordered_and_within_capture(sequences: &[u64], through: u64) {
    let accepted = permits_point_sequences(sequences, through);
    let gaps: &[u64] = &[1, 9];
    let repeats: &[u64] = &[1, 1];
    let unordered: &[u64] = &[9, 1];
    let zero_first: &[u64] = &[0];
    let after_capture: &[u64] = &[10];
    proof {
        assert forall |i: int| 0 <= i < gaps@.len()
            implies #[trigger] admissible_point_sequence(gaps@, 9, i) by {
                assert(i == 0 || i == 1);
            }
        assert(!admissible_point_sequence(repeats@, 9, 1));
        assert(!admissible_point_sequence(unordered@, 9, 1));
        assert(!admissible_point_sequence(zero_first@, 9, 0));
        assert(!admissible_point_sequence(after_capture@, 9, 0));
    }
    let gapped = permits_point_sequences(gaps, 9);
    let duplicate = permits_point_sequences(repeats, 9);
    let descending = permits_point_sequences(unordered, 9);
    let zero = permits_point_sequences(zero_first, 9);
    let above = permits_point_sequences(after_capture, 9);
    let empty = permits_point_sequences(&[], 9);
    assert((accepted ==> 1 <= sequences@.len() <= 32) && gapped && !duplicate && !descending && !zero && !above && !empty); // checks captured_point_sequences with agent_log_point_rules_client::points_stay_ordered_and_within_capture in agent_log_capture_rules::captured_points_obey_original_bounds_and_order
}

}
