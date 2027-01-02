use layer3_adapter::hosted::{
    retained_control_approval_matches, retained_control_output_covers, retained_ready_matches,
};
use vstd::prelude::*;

verus! {
fn archive_and_ack_cover_the_same_control_stream() {
    let original = (Some("stream"), 4, Some("first"));
    let fresh = (Some("stream"), 5, Some("later"));
    let advanced = retained_control_output_covers(original, fresh, "stream", 5, 6, Some("later"));
    let too_new = retained_control_output_covers(original, fresh, "stream", 6, 7, None);
    let old_ack = retained_control_output_covers(original, fresh, "stream", 4, 6, Some("first"));
    let tampered_old_ack = retained_control_output_covers(original, fresh, "stream", 4, 6, Some("wrong"));
    let native = retained_control_output_covers(original, fresh, "stream", 5, 6, None);
    let foreign = retained_control_output_covers(original, fresh, "other", 4, 6, None);
    let changed = retained_control_output_covers(original, fresh, "stream", 5, 6, Some("wrong"));
    let short = retained_control_output_covers(original, fresh, "stream", 3, 3, None);
    let zero = retained_control_output_covers((None, 0, None), (None, 0, None), "stream", 0, 2, None);
    assert(advanced && old_ack && native && !tampered_old_ack && !too_new && !foreign && !changed && !short && zero); // checks retained_control_output_rule with archive_and_ack_cover_the_same_control_stream in hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
}

fn native_answer_has_the_same_pending_request() {
    let answer = retained_control_approval_matches(Some("a"), Some("a"));
    let different = retained_control_approval_matches(Some("a"), Some("b"));
    let absent = retained_control_approval_matches(Some("a"), None);
    let stop = retained_control_approval_matches(None, None);
    assert(answer && !different && !absent && stop); // checks retained_control_approval_rule with native_answer_has_the_same_pending_request in hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
}

fn ready_boundary_has_no_gap_or_foreign_stream() {
    let current = retained_ready_matches(true, true, 4, 5, 6, true, true);
    let gap = retained_ready_matches(true, true, 4, 6, 6, true, true);
    let foreign = retained_ready_matches(true, false, 4, 5, 6, true, true);
    let digest = retained_ready_matches(true, true, 4, 5, 6, false, false);
    let initial = retained_ready_matches(true, true, 0, 1, 2, false, false);
    assert(current && !gap && !foreign && !digest && initial); // checks retained_ready_rule with ready_boundary_has_no_gap_or_foreign_stream in hosted::provider_endpoint_tests::ready_retained_boundary_checks_the_pinned_stream_and_contiguous_cursor
}
}
