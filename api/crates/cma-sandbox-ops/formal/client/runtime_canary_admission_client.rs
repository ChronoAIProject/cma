use cma_sandbox_ops::runtime_canary_admission_rules::{
    runtime_canary_write_refusal, RuntimeCanaryRefusal as Refusal, RuntimeCanaryWriteFailure as Failure,
};
use vstd::prelude::*;

verus! {

pub fn check_runtime_canary_write_refusal_rule() {
    let closed = runtime_canary_write_refusal(Failure::Closed);
    let conflict = runtime_canary_write_refusal(Failure::Refused);
    let forbidden = runtime_canary_write_refusal(Failure::OwnerUnavailable);
    let store = runtime_canary_write_refusal(Failure::Store);
    let driver = runtime_canary_write_refusal(Failure::Driver);
    let unresolved = runtime_canary_write_refusal(Failure::Unresolved);
    assert(closed == Refusal::Closed && conflict == Refusal::Conflict && forbidden == Refusal::Forbidden && store == Refusal::Unavailable && driver == Refusal::Unavailable && unresolved == Refusal::Unavailable); // checks runtime_canary_write_refusal_rule with runtime_canary_admission_client::check_runtime_canary_write_refusal_rule in lifecycle_validation::canary_write_refusals_keep_the_original_public_dispositions
}


pub fn check_runtime_canary_dispatch_rule() {
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        runtime_canary_dispatch, RuntimeCanaryDispatch, RuntimeCanaryRedemption,
    };
    let created = runtime_canary_dispatch(RuntimeCanaryRedemption::Created("new operation"));
    let replay = runtime_canary_dispatch(RuntimeCanaryRedemption::Retained("retained operation"));
    assert(created == RuntimeCanaryDispatch::Schedule("new operation") && replay == RuntimeCanaryDispatch::ResumeThenSchedule("retained operation")); // checks runtime_canary_dispatch_rule with runtime_canary_admission_client::check_runtime_canary_dispatch_rule in lifecycle_validation::canary_replay_resumes_exact_operation_before_scheduling
}

}
