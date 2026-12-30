use cma_usage::{self as usage, usage_export::EvidenceError};
use vstd::prelude::*;

verus! {

fn check_producer_destination() {
    let accepted = [b'f'; 64];
    let uppercase = [b'F'; 64];
    let short = [b'f'; 63];
    let valid_bytes: &[u8] = &accepted;
    let invalid_bytes: &[u8] = &uppercase;
    let short_bytes: &[u8] = &short;
    assert(valid_bytes@.len() == 64);
    assert forall |index: int| 0 <= index < 64 implies
        #[trigger] valid_bytes@[index] == 102u8 by {
        assert(valid_bytes@[index] == accepted@[index]);
    }
    assert(invalid_bytes@[0] == b'F');
    assert(short_bytes@.len() == 63);
    let good = usage::producer_destination(valid_bytes);
    let bad = usage::producer_destination(invalid_bytes);
    let small = usage::producer_destination(short_bytes);
    assert(good && !bad && !small); // checks destination_rule as export_producer_destination with check_producer_destination in allocated_custody::allocated_producer_binds_exact_destination_and_fence
}

fn check_producer_custody(version: i64) {
    let held = usage::producer_custody(version, true, true);
    assert((held == Ok(true)) <==> version == 1); // checks producer_custody_rule as export_producer_custody with check_producer_custody in allocated_custody::allocated_producer_binds_exact_destination_and_fence
    let open = usage::producer_custody(1, true, false);
    let foreign = usage::producer_custody(1, false, true);
    assert(open == Ok(false) && foreign == Err(EvidenceError::Corrupt));
}

fn check_stream_continues(started_at: u64) {
    let retained = usage::StreamWatermark { tracking_start: 20, revision: 3, ended_at: 120 };
    let eligible = usage::stream_continues(true, true, retained, 20, 4, started_at);
    assert(eligible <==> started_at >= 120); // checks stream_continuation_rule as export_stream_continuation with check_stream_continues in allocated_custody::allocated_capture_keeps_incarnation_and_source_gap
    let overlap = usage::stream_continues(
        true, true, usage::StreamWatermark { tracking_start: 20, revision: 3, ended_at: 120 }, 20, 4, 119,
    );
    let touching = usage::stream_continues(
        true, true, usage::StreamWatermark { tracking_start: 20, revision: 3, ended_at: 120 }, 20, 4, 120,
    );
    assert(!overlap && touching);
}

fn check_initial_stream_complete(revision: u64) {
    let initial = usage::initial_stream_complete(true, revision);
    assert(initial <==> revision == 1);
    let gap = usage::initial_stream_complete(true, 2);
    let complete = usage::initial_stream_complete(true, 1);
    assert(!gap && complete); // checks initial_stream_scope_rule as export_initial_stream_scope with check_initial_stream_complete in allocated_custody::allocated_capture_keeps_incarnation_and_source_gap
}

fn check_capture_continuation(started_at: u64) {
    let contiguous = usage::capture_continuation(
        Some(usage::PreviousCapture { revision: 7, ended_at: 60 }), 8, started_at, false,
    );
    assert(contiguous.0 == Some(7) && (contiguous.1 <==> started_at != 60)); // checks capture_continuation_rule as export_capture_continuation with check_capture_continuation in allocated_custody::allocated_capture_keeps_incarnation_and_source_gap
    let baseline = usage::capture_continuation(
        Some(usage::PreviousCapture { revision: 7, ended_at: 60 }), 8, 60, true,
    );
    let fresh = usage::capture_continuation(None, 8, 60, true);
    assert(baseline == (Some(7), true) && fresh == (None, false));
}

}
