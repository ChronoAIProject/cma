use cma_core_store::agent_log_segments::capture_points::rules::{
    capture_source, captured_sequence, complete_points, CaptureSource,
};
use vstd::prelude::*;

verus! {

fn each_point_matches_the_requested_agent_and_position() {
    proof {
        reveal_strlit("agt_fixture");
        reveal_strlit("agt_other");
    }
    let row = [4u64, 7u64];
    let valid = captured_sequence("agt_fixture", "agt_fixture", &row, 1, 7);
    let replayed = captured_sequence("agt_fixture", "agt_fixture", &row, 1, 4);
    let other = captured_sequence("agt_fixture", "agt_other", &row, 1, 7);
    let extra = captured_sequence("agt_fixture", "agt_fixture", &row, 2, 7);
    assert(valid && !replayed && !other && !extra); // checks captured_sequence_rule with each_point_matches_the_requested_agent_and_position in agent_log_capture_points::ordered_points_check_original_leaf_and_complete_only_at_the_end
}

fn completion_requires_the_exact_requested_count() {
    let valid = complete_points(2, 2);
    let short = complete_points(2, 1);
    let extra = complete_points(2, 3);
    assert(valid && !short && !extra); // checks captured_sequence_count_rule with completion_requires_the_exact_requested_count in agent_log_capture_points::ordered_points_check_original_leaf_and_complete_only_at_the_end
}

fn a_budget_selects_the_preview() {
    let preview = capture_source(Some(7u64), Some(1u64));
    let cursor = capture_source(None::<u64>, Some(1u64));
    let missing = capture_source(None::<u64>, None::<u64>);
    assert((preview matches CaptureSource::Preview(7)) && (cursor matches CaptureSource::Cursor(1)) && missing is Missing); // checks capture_point_source_rule with a_budget_selects_the_preview in agent_log_capture_points::a_budget_selects_the_preview_before_an_open_cursor
}

}
