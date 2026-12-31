use cma_types::clock::utc_text_result;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_first_message_failure_rule(
    left: &FirstMessageFailureShape<'_>, right: &FirstMessageFailureShape<'_>, equal: bool,
) -> bool {
    equal == ((left.code@, left.detail@, left.retryable, left.occurred_at@)
        == (right.code@, right.detail@, right.retryable, right.occurred_at@))
}

pub open spec fn first_message_dispatch_is_empty(row: &FirstMessageShape<'_>) -> bool {
    row.dispatch_generation == 0 && row.dispatch_fenced_at is None
        && row.write_confirmed_at is None && row.execution_observed_at is None
}

pub open spec fn first_message_never_attempted(row: &FirstMessageShape<'_>) -> bool {
    first_message_dispatch_is_empty(row) && row.attempt == 0 && row.recovery_generation == 0
        && row.fence_sequence == 0 && row.turn_sequence is None
}

pub open spec fn first_message_unattempted_rule(row: &FirstMessageShape<'_>, unattempted: bool) -> bool {
    unattempted <==> first_message_never_attempted(row)
}

pub open spec fn first_message_startup_rule(row: &FirstMessageShape<'_>, step: FirstMessageStartupStep) -> bool {
    &&& step is Retain <==> row.state is Failed && first_message_never_attempted(row)
    &&& step is Fail <==> row.state is Queued && first_message_never_attempted(row)
}

pub open spec fn first_message_fenced(row: &FirstMessageShape<'_>) -> bool {
    &&& row.attempt > 0
    &&& row.dispatch_generation > 0
    &&& row.fence_sequence > 0
    &&& row.dispatch_fenced_at is Some
    &&& row.turn_sequence is Some && row.turn_sequence->0 > 0
}

pub open spec fn first_message_nonterminal(row: &FirstMessageShape<'_>) -> bool {
    row.completed_at is None && row.failed_at is None && row.failure is None
}

pub open spec fn initial_first_message_matches(row: &FirstMessageShape<'_>, valid: bool) -> bool {
    valid <==> (row.state is Queued && first_message_dispatch_is_empty(row)
        && first_message_nonterminal(row) && row.attempt == 0 && row.recovery_generation == 0
        && row.fence_sequence == 0 && row.turn_sequence is None)
}

pub open spec fn first_message_failed_evidence(row: &FirstMessageShape<'_>) -> bool {
    row.failed_at is Some && row.completed_at is None && row.failure is Some
}

pub open spec fn first_message_startup_refusal(code: &str) -> bool {
    ||| code@ == "agent_startup_failed"@
    ||| code@ == "owner_budget_exhausted"@
    ||| code@ == "turn_budget_exhausted"@
    ||| code@ == "budget_unavailable"@
    ||| code@ == "platform_budget_exhausted"@
    ||| code@ == "session_capacity_unavailable"@
}

pub open spec fn first_message_before_dispatch_failure(row: &FirstMessageShape<'_>) -> bool {
    match row.failure {
        None => false,
        Some(failure) => !failure.retryable && (
            (failure.code@ == "runtime_lost"@ && first_message_dispatch_is_empty(row))
            || (first_message_never_attempted(row) && (
                failure.code@ == "trigger_command_refused_before_dispatch"@
                || (first_message_startup_refusal(failure.code)
                    && row.failed_at is Some
                    && row.failed_at->0@ == failure.occurred_at@)))),
    }
}

pub open spec fn first_message_shape_matches(row: &FirstMessageShape<'_>, valid: bool) -> bool {
    &&& row.state is Queued ==> (valid == (first_message_dispatch_is_empty(row) && first_message_nonterminal(row)))
    &&& row.state is DispatchFenced ==> (valid == (first_message_fenced(row) && first_message_nonterminal(row)
        && row.write_confirmed_at is None && row.execution_observed_at is None))
    &&& row.state is WriteConfirmed ==> (valid == (first_message_fenced(row) && first_message_nonterminal(row)
        && row.write_confirmed_at is Some && row.execution_observed_at is None))
    &&& row.state is ExecutionObserved ==> (valid == (first_message_fenced(row)
        && first_message_nonterminal(row) && row.execution_observed_at is Some))
    &&& row.state is Completed ==> (valid == (first_message_fenced(row)
        && row.completed_at is Some && row.failure is None))
    &&& row.state is Failed ==> (valid == (first_message_failed_evidence(row)
        && (first_message_fenced(row) || first_message_before_dispatch_failure(row))))
    &&& row.state is RecoveryRequired ==> (valid == (first_message_fenced(row) && first_message_failed_evidence(row)))
}


pub open spec fn first_message_text_matches(text: &str, limit: usize, valid: bool) -> bool {
    valid == (text.spec_bytes().len() <= limit
        && exists|i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace())
}

pub open spec fn first_message_timestamp(time: &str) -> bool {
    !utc_text_result(time, None)
}

pub open spec fn first_message_optional_time(time: Option<&str>) -> bool {
    time is Some ==> first_message_timestamp(time->0)
}

pub open spec fn first_message_failure_fields(failure: &FirstMessageFailureShape<'_>) -> bool {
    first_message_text_matches(failure.code, 128, true)
        && first_message_text_matches(failure.detail, 4096, true)
        && first_message_timestamp(failure.occurred_at)
}

pub open spec fn first_message_record_digest_matches(
    record: &FirstMessageRecordView<'_>, computed_digest: Option<&str>,
) -> bool {
    computed_digest is Some && computed_digest->0@ == record.payload_sha256@
}

pub open spec fn first_message_format_matches(input: FirstMessageFormat<'_>, valid: bool) -> bool {
    valid == match input {
        FirstMessageFormat::Failure(failure) => first_message_failure_fields(failure),
        FirstMessageFormat::Record(record, computed_digest) => {
            let fields = &record.delivery;
            &&& first_message_text_matches(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES, true)
            &&& first_message_text_matches(record.text, MAX_FIRST_MESSAGE_BYTES, true)
            &&& first_message_record_digest_matches(record, computed_digest)
            &&& first_message_timestamp(record.queued_at)
            &&& first_message_optional_time(fields.dispatch_fenced_at)
            &&& first_message_optional_time(fields.write_confirmed_at)
            &&& first_message_optional_time(fields.execution_observed_at)
            &&& first_message_optional_time(fields.completed_at)
            &&& first_message_optional_time(fields.failed_at)
            &&& (fields.failure is Some ==> first_message_failure_fields(&fields.failure->0))
        },
    }
}

pub open spec fn first_message_record_rule(
    record: &FirstMessageRecordView<'_>, computed_digest: Option<&str>, checked: Result<(), SandboxModelError>,
) -> bool {
    checked == if !first_message_format_matches(FirstMessageFormat::Record(record, computed_digest), true) {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.conversation.first_message" })
    } else if !first_message_shape_matches(&record.delivery, true) {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.conversation.first_message.state" })
    } else {
        Ok::<(), SandboxModelError>(())
    }
}
}
