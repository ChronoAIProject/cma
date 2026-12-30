use cma_sandbox_domain::store::lifecycle_retry_step;
use vstd::prelude::*;

verus! {

pub fn check_retry_step(tag: Option<&str>, kind: Option<&str>) {
    let failed = lifecycle_retry_step(Some("work_step_failed"), Some("run_lifecycle_operation"));
    let foreign = lifecycle_retry_step(Some("work_step_failed"), Some("other"));
    assert(failed is Failed && foreign is Other); // checks lifecycle_retry_step_rule with check_retry_step in store_cases::sandbox_retry_uses_first_failure_after_last_completed_lifecycle_step
    let complete = lifecycle_retry_step(Some("work_step_completed"), Some("run_lifecycle_operation"));
    let absent = lifecycle_retry_step(None, Some("run_lifecycle_operation"));
    assert(complete is Completed && absent is Other);
    let result = lifecycle_retry_step(tag, kind);
    assert(result is Failed ==> tag is Some && tag->0@ == "work_step_failed"@);
    assert(result is Completed ==> tag is Some && tag->0@ == "work_step_completed"@);
    assert(!(result is Other) ==> kind is Some && kind->0@ == "run_lifecycle_operation"@);
}

}
