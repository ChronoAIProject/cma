use crate::first_message_shape::{
    first_message_dispatch_is_empty, first_message_never_attempted, first_message_startup_refusal,
};

verus! {

pub open spec fn first_message_without_dispatch_result(record: &FirstMessageShape, absent: bool) -> bool {
    absent <==> first_message_dispatch_is_empty(record)
}

pub open spec fn unattempted_runtime_loss_result(record: &FirstMessageShape, allowed: bool) -> bool {
    let loss = record.failure matches Some(failure)
        && failure.code@ == "runtime_lost"@ && !failure.retryable;
    allowed <==> first_message_dispatch_is_empty(record) && loss
}

pub open spec fn unattempted_common_failure_result(record: &FirstMessageShape, allowed: bool) -> bool {
    let refusal = record.failure matches Some(failure)
        && failure.code@ == "trigger_command_refused_before_dispatch"@ && !failure.retryable;
    allowed <==> first_message_never_attempted(record) && refusal
}

pub open spec fn unattempted_startup_failure_result(record: &FirstMessageShape, allowed: bool) -> bool {
    let refusal = record.failure matches Some(failure)
        && first_message_startup_refusal(failure.code) && !failure.retryable
        && (record.failed_at matches Some(at) && at@ == failure.occurred_at@);
    allowed <==> first_message_never_attempted(record) && refusal
}

}
