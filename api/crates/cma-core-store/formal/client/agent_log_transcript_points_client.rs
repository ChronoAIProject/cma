use cma_core_store::agent_log_segments::transcript_materialize::rules::{
    earlier_point, header_points, next_point,
};
use vstd::prelude::*;

verus! {

fn earlier_point_uses_the_remaining_distinct_position() {
    let first = earlier_point(Some(4), Some(2), None);
    let second = earlier_point(Some(4), Some(2), Some(2));
    let done = earlier_point(Some(4), Some(2), Some(4));
    assert(first == Some(2u64) && second == Some(4u64) && done == None); // checks transcript_earlier_point_rule with earlier_point_uses_the_remaining_distinct_position in agent_log_transcript_points::header_points_are_ordered_distinct_and_exact
}

fn next_point_uses_all_four_original_positions() {
    let metadata = next_point(4, 2, Some(5), Some(7), 4);
    let ending = next_point(4, 2, Some(5), Some(7), 5);
    let done = next_point(4, 2, Some(5), Some(7), 7);
    assert(metadata == Some(5u64) && ending == Some(7u64) && done == None); // checks transcript_next_point_rule with next_point_uses_all_four_original_positions in agent_log_transcript_points::header_points_are_ordered_distinct_and_exact
}

fn header_positions_are_exact_and_strictly_ordered() {
    let full = header_points(4, 2, Some(7), Some(5));
    let repeated = header_points(4, 4, Some(7), Some(7));
    let absent = header_points(4, 2, None, None);
    assert(full@ =~= seq![2u64, 4u64, 5u64, 7u64] // checks transcript_header_points_rule with header_positions_are_exact_and_strictly_ordered in agent_log_transcript_points::header_points_are_ordered_distinct_and_exact
        && repeated@ =~= seq![4u64, 7u64]
        && absent@ =~= seq![2u64, 4u64]);
}

}
