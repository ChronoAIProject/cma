use cma_sandbox_domain::first_message_shape::{
    first_message_startup_route, valid_first_message_format, valid_first_message_shape, FirstMessageFormat,
    valid_first_message_text, FirstMessageDelivery, FirstMessageFailureShape, FirstMessageRecordView,
    FirstMessageShape,
};
use vstd::prelude::*;

verus! {

fn failed_before_dispatch<'a>(code: &'a str, failed_at: &'a str, occurred_at: &'a str) -> (row: FirstMessageShape<'a>)
    ensures
        row.state is Failed,
        row.attempt == 0,
        row.recovery_generation == 0,
        row.fence_sequence == 0,
        row.dispatch_generation == 0,
        row.turn_sequence is None,
        row.dispatch_fenced_at is None,
        row.write_confirmed_at is None,
        row.execution_observed_at is None,
        row.completed_at is None,
        row.failed_at == Some(failed_at),
        row.failure is Some,
        row.failure->0.code == code,
        !row.failure->0.retryable,
        row.failure->0.occurred_at == occurred_at,
{
    FirstMessageShape {
        state: FirstMessageDelivery::Failed,
        attempt: 0,
        recovery_generation: 0,
        fence_sequence: 0,
        dispatch_generation: 0,
        turn_sequence: None,
        dispatch_fenced_at: None,
        write_confirmed_at: None,
        execution_observed_at: None,
        completed_at: None,
        failed_at: Some(failed_at),
        failure: Some(FirstMessageFailureShape { code, detail: "detail", retryable: false, occurred_at }),
    }
}

pub fn check_first_message_shape_requires_exact_startup_failure_time() {
    proof {
        reveal_strlit("before");
        reveal_strlit("after");
    }
    let crossed = failed_before_dispatch("agent_startup_failed", "before", "after");
    let refused = valid_first_message_shape(&crossed);
    assert(!refused); // checks first_message_shape_matches with first_message_shape_client::check_first_message_shape_requires_exact_startup_failure_time in first_message_delivery_shape_checks_undispatched_failures
    let exact = failed_before_dispatch("agent_startup_failed", "before", "before");
    let accepted = valid_first_message_shape(&exact);
    assert(accepted);
    let runtime_lost = failed_before_dispatch("runtime_lost", "before", "after");
    let preserved = valid_first_message_shape(&runtime_lost);
    assert(preserved);
}
}

verus! {

pub fn check_first_message_text() {
    proof {
        reveal_strlit("a");
        reveal_strlit(" ");
        vstd::string::is_ascii_spec_bytes("a");
        vstd::string::is_ascii_spec_bytes(" ");
    }
    let bound = valid_first_message_text("a", 1);
    assert(bound); // checks first_message_text_matches with first_message_shape_client::check_first_message_text in first_message_input_keeps_bounds_and_digest_identity
    let absent = valid_first_message_text(" ", 1);
    assert(!absent);
    let too_long = valid_first_message_text("a", 0);
    assert(!too_long);
}

pub fn check_first_message_failure() {
    proof {
        reveal_strlit("x");
        reveal_strlit("bad");
        vstd::string::is_ascii_spec_bytes("x");
        vstd::string::is_ascii_spec_bytes("bad");
    }
    let failure = FirstMessageFailureShape { code: "x", detail: "x", retryable: false, occurred_at: "bad" };
    let bad = valid_first_message_format(FirstMessageFormat::Failure(&failure));
    assert(!bad);
}

pub fn check_first_message_digest() {
    proof {
        reveal_strlit("x");
        reveal_strlit("y");
        assert("x"@ != "y"@);
    }
    let record = FirstMessageRecordView {
        origin_key: "x",
        text: "x",
        payload_sha256: "x",
        queued_at: "1970-01-01T00:00:00Z",
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::Queued,
            attempt: 0,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            turn_sequence: None,
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
        },
    };
    let mismatch = valid_first_message_format(FirstMessageFormat::Record(&record, Some("y")));
    assert(!mismatch); // checks first_message_format_matches with first_message_shape_client::check_first_message_digest in first_message_input_keeps_bounds_and_digest_identity
    let missing = valid_first_message_format(FirstMessageFormat::Record(&record, None));
    assert(!missing);
}
}

verus! {

pub fn check_initial_delivery(row: &FirstMessageShape) {
    use cma_sandbox_domain::first_message_shape::valid_initial_first_message;
    let accepted = valid_initial_first_message(row);
    assert(accepted ==> row.state is Queued && row.attempt == 0 && row.recovery_generation == 0 && row.fence_sequence == 0 && row.turn_sequence is None); // checks initial_first_message_matches with first_message_shape_client::check_initial_delivery in first_message_shape::initial_delivery_distinguishes_retained_retries
    assert(accepted ==> row.dispatch_generation == 0 && row.dispatch_fenced_at is None
        && row.write_confirmed_at is None && row.execution_observed_at is None
        && row.completed_at is None && row.failed_at is None && row.failure is None);
    let mut queued = FirstMessageShape {
        state: FirstMessageDelivery::Queued,
        attempt: 0,
        recovery_generation: 0,
        fence_sequence: 0,
        dispatch_generation: 0,
        turn_sequence: None,
        dispatch_fenced_at: None,
        write_confirmed_at: None,
        execution_observed_at: None,
        completed_at: None,
        failed_at: None,
        failure: None,
    };
    let admitted = valid_initial_first_message(&queued);
    assert(admitted);
    queued.attempt = 1;
    let retry = valid_initial_first_message(&queued);
    assert(!retry);
}

}

verus! {

pub fn check_first_message_startup_route() {
    let failed = failed_before_dispatch("agent_startup_failed", "before", "before");
    let queued = FirstMessageShape {
        state: FirstMessageDelivery::Queued, failed_at: None, failure: None, ..failed
    };
    let before_first = first_message_startup_route(&queued);
    let attempted = FirstMessageShape { attempt: 1, ..queued };
    let rejected = first_message_startup_route(&attempted);
    let recovered = FirstMessageShape { recovery_generation: 1, ..queued };
    let rejected_retry = first_message_startup_route(&recovered);
    let preserved = first_message_startup_route(&failed);
    assert(before_first is FailQueued && rejected is Refuse && rejected_retry is Refuse && preserved is PreserveFailure); // checks first_message_startup_route_rule with first_message_shape_client::check_first_message_startup_route in first_message::startup_failure_routes_exact_retained_delivery
}

} // verus!
