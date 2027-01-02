use cma_sandbox_domain::first_message_failure::*;
use cma_sandbox_domain::first_message_shape::{
    FirstMessageDelivery, FirstMessageFailureShape, FirstMessageShape,
};
use vstd::prelude::*;

verus! {

fn retained_failure<'a>(
    code: &'a str, at: &'a str, occurred_at: &'a str, retryable: bool, attempt: u32,
) -> (record: FirstMessageShape<'a>)
    ensures
        record.state is Failed,
        record.attempt == attempt && record.recovery_generation == 0,
        record.fence_sequence == 0 && record.dispatch_generation == 0,
        record.turn_sequence is None,
        record.dispatch_fenced_at is None && record.write_confirmed_at is None
            && record.execution_observed_at is None && record.completed_at is None,
        record.failed_at == Some(at),
        record.failure is Some && record.failure->0.code == code
            && record.failure->0.occurred_at == occurred_at && record.failure->0.retryable == retryable,
{
    FirstMessageShape {
        state: FirstMessageDelivery::Failed,
        attempt,
        recovery_generation: 0,
        fence_sequence: 0,
        dispatch_generation: 0,
        turn_sequence: None,
        dispatch_fenced_at: None,
        write_confirmed_at: None,
        execution_observed_at: None,
        completed_at: None,
        failed_at: Some(at),
        failure: Some(FirstMessageFailureShape {code, detail: "Retained failure", retryable, occurred_at}),
    }
}

pub fn check_no_dispatch_marks_each_recorded_field() {
    let row = retained_failure("runtime_lost", "one", "two", false, 2);
    let absent = first_message_without_dispatch(&row);
    let written = first_message_without_dispatch(&FirstMessageShape { write_confirmed_at: Some("one"), ..row });
    assert(absent && !written); // checks first_message_without_dispatch_result with check_no_dispatch_marks_each_recorded_field in first_message_failure::every_retained_dispatch_field_prevents_runtime_loss_before_dispatch
}

pub fn check_runtime_loss_retains_other_attempt_coordinates() {
    let prior = retained_failure("runtime_lost", "one", "two", false, 2);
    let retained = unattempted_runtime_loss(&FirstMessageShape { fence_sequence: 8, turn_sequence: Some(9), ..prior });
    let retryable = retained_failure("runtime_lost", "one", "two", true, 2);
    let refused = unattempted_runtime_loss(&retryable);
    assert(retained && !refused); // checks unattempted_runtime_loss_result with check_runtime_loss_retains_other_attempt_coordinates in first_message_failure::runtime_loss_keeps_old_attempt_coordinates_and_requires_a_nonretryable_reason
}

pub fn check_common_failure_requires_the_empty_attempt() {
    let original = retained_failure("trigger_command_refused_before_dispatch", "one", "two", false, 0);
    let attempted = retained_failure("trigger_command_refused_before_dispatch", "one", "two", false, 2);
    let exact = unattempted_common_failure(&original);
    let refused = unattempted_common_failure(&attempted);
    assert(exact && !refused); // checks unattempted_common_failure_result with check_common_failure_requires_the_empty_attempt in first_message_failure::common_refusal_cannot_close_an_attempted_message
}

pub fn check_startup_refusal_binds_the_exact_time() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let original = retained_failure("owner_budget_exhausted", "one", "one", false, 0);
    let crossed = retained_failure("owner_budget_exhausted", "one", "two", false, 0);
    let exact = unattempted_startup_failure(&original);
    let refused = unattempted_startup_failure(&crossed);
    assert(exact && !refused); // checks unattempted_startup_failure_result with check_startup_refusal_binds_the_exact_time in first_message_failure::startup_refusal_needs_an_expected_code_and_identical_times
}


pub fn check_startup_publication_preserves_existing_failure(at: &str) {
    let original = retained_failure("owner_budget_exhausted", "one", "one", false, 0);
    let retained = first_message_startup_publication(&original, at);
    assert(retained is Retain);
    let queued = FirstMessageShape {
        state: FirstMessageDelivery::Queued,
        failure: None,
        failed_at: None,
        ..original
    };
    let attempted = FirstMessageShape { attempt: 1, ..queued };
    let refused = first_message_startup_publication(&attempted, at);
    assert(refused is Refuse);

    let publication = first_message_startup_publication(&queued, at);
    assert(publication is Publish);
    assert(publication->0 is Failed);
    assert(publication->1.code@ == "agent_startup_failed"@);
    assert(publication->1.detail@ == "Conversation startup failed before dispatch. Inspect the Agent failure; after repair, create a replacement Agent."@);
    assert(publication->1.occurred_at == at);
    assert(!publication->1.retryable); // checks first_message_startup_publication_result with check_startup_publication_preserves_existing_failure in first_message_failure::startup_publication_keeps_the_original_disposition_and_failure_fields
}


}
