use layer3_adapter::hosted::retained_control_output_covers;
use vstd::prelude::*;

verus! {
fn exact_stream_interval_contains_the_committed_cursor() {
    let before_ack = retained_control_output_covers(Some("stream"), 7, Some("payload"), "stream", 6, 9, Some("previous"));
    let after_ack = retained_control_output_covers(Some("stream"), 7, Some("payload"), "stream", 7, 9, Some("payload"));
    let early = retained_control_output_covers(Some("stream"), 7, Some("payload"), "stream", 3, 6, None);
    let lost = retained_control_output_covers(Some("stream"), 7, Some("payload"), "stream", 8, 9, None);
    let foreign = retained_control_output_covers(Some("stream"), 7, Some("payload"), "other", 6, 9, None);
    let altered = retained_control_output_covers(Some("stream"), 7, Some("payload"), "stream", 7, 9, Some("other"));
    let before_output = retained_control_output_covers(None, 0, None, "stream", 0, 2, None);
    let lost_first_frame = retained_control_output_covers(None, 0, None, "stream", 1, 2, None);
    assert(before_output && !lost_first_frame && before_ack && after_ack && !early && !lost && !foreign && !altered); // checks retained_control_output_rule with exact_stream_interval_contains_the_committed_cursor in hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
}
}
