use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::first_message_shape::{
    checked_first_message, same_first_message_failure, valid_first_message_format, valid_first_message_shape, FirstMessageFormat,
    valid_first_message_text, FirstMessageDelivery, FirstMessageFailureShape, FirstMessageRecordView,
    FirstMessageShape,
};
use cma_sandbox_domain::first_message_shape::{
    first_message_startup_step, first_message_unattempted, FirstMessageStartupStep,
};
use vstd::prelude::*;

verus! {

pub fn check_retained_first_message_failure_rule(
    left: &FirstMessageFailureShape<'_>,
    right: &FirstMessageFailureShape<'_>,
) {
    let equal = same_first_message_failure(left, right);
    assert(equal ==> left.occurred_at@ == right.occurred_at@); // checks retained_first_message_failure_rule with first_message_shape_client::check_retained_first_message_failure_rule in first_message_shape::retained_failure_equality_keeps_all_evidence

    assert(equal == (left.code@ == right.code@ && left.detail@ == right.detail@
        && left.retryable == right.retryable && left.occurred_at@ == right.occurred_at@));
    proof { reveal_strlit("before"); reveal_strlit("after"); }
    let original = FirstMessageFailureShape {
        code: "runtime_lost", detail: "lost", retryable: false, occurred_at: "before",
    };
    let changed = FirstMessageFailureShape {
        code: "runtime_lost", detail: "lost", retryable: false, occurred_at: "after",
    };
    let replay = same_first_message_failure(&original, &original);
    let refused = same_first_message_failure(&original, &changed);
    assert(replay && !refused);
}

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
    let refused_text = checked_first_message(&record, Some("y"));
    assert(refused_text == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.conversation.first_message" })); // checks first_message_record_rule with first_message_shape_client::check_first_message_digest in first_message_shape::a_stored_record_names_its_first_broken_part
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


pub fn check_first_message_unattempted(attempt: u32, turn: Option<u64>) {
    let original = failed_before_dispatch("runtime_lost", "at", "at");
    let fresh = first_message_unattempted(&original);
    let attempted = first_message_unattempted(&FirstMessageShape { attempt, turn_sequence: turn, ..original });
    let fenced = first_message_unattempted(&FirstMessageShape { fence_sequence: 1, ..original });
    let ghost exact = fresh && !fenced && (attempted <==> attempt == 0 && turn is None);
    assert(exact); // checks first_message_unattempted_rule with first_message_shape_client::check_first_message_unattempted in first_message_shape::every_attempt_field_marks_a_message_as_attempted
}

pub fn check_first_message_startup_step(state: FirstMessageDelivery, attempt: u32) {
    let original = failed_before_dispatch("runtime_lost", "at", "at");
    let step = first_message_startup_step(&FirstMessageShape { state, attempt, ..original });
    let ghost expected = if attempt == 0 && state is Failed {
        FirstMessageStartupStep::Retain
    } else if attempt == 0 && state is Queued {
        FirstMessageStartupStep::Fail
    } else {
        FirstMessageStartupStep::Refuse
    };
    assert(step == expected); // checks first_message_startup_rule with first_message_shape_client::check_first_message_startup_step in first_message_shape::a_failed_startup_fails_a_queued_message_once
}

}
