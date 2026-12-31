use cma_runtime_wire::runtime_failure::capacity::{RuntimeCapacityKind, RuntimeWorkloadClass};
use cma_sandbox_adapter::runtime_stream_policy::*;
use vstd::prelude::*;

verus! {

pub fn stream_admission_preserves_the_continuity_reserve() {
    let request = runtime_stream_admission(RuntimeStreamKind::Request);
    let conversation = runtime_stream_admission(RuntimeStreamKind::Conversation);
    let desktop = runtime_stream_admission(RuntimeStreamKind::Desktop);
    let continuity = runtime_stream_admission(RuntimeStreamKind::ContinuityConversation);
    proof {
        let ordinary_request = request == (RuntimeCapacityKind::Request, RuntimeWorkloadClass::Ordinary);
        let ordinary_chat = conversation == (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Ordinary);
        let ordinary_desktop = desktop == (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Ordinary);
        let priority_chat = continuity == (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Continuity);
        assert(ordinary_request && ordinary_chat && ordinary_desktop && priority_chat); // checks runtime_stream_admission_rule with runtime_stream::stream_admission_preserves_the_continuity_reserve in runtime_stream::stream_admission_and_refusal_keep_original_classes
    }
}

pub fn opening_budget_is_the_original_ten_seconds() {
    let immediate = runtime_stream_remaining(0);
    let almost = runtime_stream_remaining(9_999_999_999);
    let exact = runtime_stream_remaining(10_000_000_000);
    let later = runtime_stream_remaining(12_000_000_000);
    assert(immediate == 10_000_000_000 && almost == 1 && exact == 0 && later == 0); // checks runtime_stream_remaining_rule with runtime_stream::opening_budget_is_the_original_ten_seconds in runtime_stream::open_checks_the_actual_pod_on_both_sides_of_authorization
}

pub fn protocol_switch_keeps_the_exact_bounded_status_classes() {
    let throttle = runtime_stream_upgrade_refusal(429);
    let bad_request = runtime_stream_upgrade_refusal(400);
    let unauthorized = runtime_stream_upgrade_refusal(401);
    let forbidden = runtime_stream_upgrade_refusal(403);
    let method = runtime_stream_upgrade_refusal(405);
    let unprocessable = runtime_stream_upgrade_refusal(422);
    let not_found = runtime_stream_upgrade_refusal(404);
    let provider_down = runtime_stream_upgrade_refusal(503);
    assert(throttle is Capacity && bad_request is Rejected && unauthorized is Rejected && forbidden is Rejected && method is Rejected && unprocessable is Rejected && not_found is Unavailable && provider_down is Unavailable); // checks runtime_stream_upgrade_refusal_rule with runtime_stream::protocol_switch_keeps_the_exact_bounded_status_classes in runtime_stream::stream_admission_and_refusal_keep_original_classes
}

pub fn successful_terminal_state_keeps_the_pipe_readable() {
    let success = runtime_stream_terminal(false, false, Some(true));
    let failure = runtime_stream_terminal(false, false, Some(false));
    let pending = runtime_stream_terminal(true, true, None);
    assert(success == (true, false) && failure == (true, true) && pending == (true, true)); // checks runtime_stream_terminal_rule with runtime_stream::successful_terminal_state_keeps_the_pipe_readable in runtime_stream::stream_terminal_and_eof_keep_buffered_reads
}

pub fn successful_close_refuses_writes_and_failure_refuses_all_io() {
    let read_after_success = runtime_stream_refuses_io(true, false, false);
    let write_after_success = runtime_stream_refuses_io(true, false, true);
    let read_after_failure = runtime_stream_refuses_io(false, true, false);
    assert(!read_after_success && write_after_success && read_after_failure); // checks runtime_stream_refuses_io_rule with runtime_stream::successful_close_refuses_writes_and_failure_refuses_all_io in runtime_stream::stream_terminal_and_eof_keep_buffered_reads
}

pub fn eof_requires_success_no_new_bytes_and_remaining_space() {
    let eof = runtime_stream_eof(true, 2, 2, 1);
    let full = runtime_stream_eof(true, 2, 2, 0);
    let data = runtime_stream_eof(true, 2, 3, 1);
    let pending = runtime_stream_eof(false, 2, 2, 1);
    assert(eof && !full && !data && !pending); // checks runtime_stream_eof_rule with runtime_stream::eof_requires_success_no_new_bytes_and_remaining_space in runtime_stream::stream_terminal_and_eof_keep_buffered_reads
}

}
