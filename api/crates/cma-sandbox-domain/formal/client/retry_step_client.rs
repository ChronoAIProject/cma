use cma_sandbox_domain::store::{
    lifecycle_retry_selection, lifecycle_retry_step, LifecycleRetryStep,
};
use vstd::prelude::*;

verus! {

pub fn check_retry_step(tag: Option<&str>, kind: Option<&str>) {
    let failed = lifecycle_retry_step(Some("work_step_failed"), Some("run_lifecycle_operation"));
    let foreign = lifecycle_retry_step(Some("work_step_failed"), Some("other"));
    assert(failed is Failed && foreign is Other); // checks lifecycle_retry_step_rule with retry_step_client::check_retry_step in store_cases::sandbox_retry_uses_first_failure_after_last_completed_lifecycle_step
    let complete = lifecycle_retry_step(Some("work_step_completed"), Some("run_lifecycle_operation"));
    let absent = lifecycle_retry_step(None, Some("run_lifecycle_operation"));
    assert(complete is Completed && absent is Other);
    let result = lifecycle_retry_step(tag, kind);
    assert(result is Failed ==> tag is Some && tag->0@ == "work_step_failed"@);
    assert(result is Completed ==> tag is Some && tag->0@ == "work_step_completed"@);
    assert(!(result is Other) ==> kind is Some && kind->0@ == "run_lifecycle_operation"@);
}


pub fn check_retry_selection(
    admitted: &[u8], appended: &[u8], step: LifecycleRetryStep, index: usize, prior: Option<usize>,
) {
    let start: &[u8] = &[b'a'; 1];
    let earlier: &[u8] = &[];
    assert(start@ =~= seq![b'a']);
    assert(earlier@.len() == 0);
    let at_start = lifecycle_retry_selection(start, start, LifecycleRetryStep::Failed, 1, Some(3));
    assert(at_start == (true, Some(1usize))); // checks lifecycle_retry_selection_rule with retry_step_client::check_retry_selection in store_cases::sandbox_retry_uses_first_failure_after_last_completed_lifecycle_step
    let previous = lifecycle_retry_selection(start, earlier, LifecycleRetryStep::Failed, 0, Some(3));
    assert(previous == (false, Some(3usize)));
    let finished = lifecycle_retry_selection(start, start, LifecycleRetryStep::Completed, 2, Some(3));
    assert(finished == (false, Some(3usize)));
    let ignored = lifecycle_retry_selection(start, start, LifecycleRetryStep::Other, 2, Some(3));
    assert(ignored == (true, Some(3usize)));
    let result = lifecycle_retry_selection(admitted, appended, step, index, prior);
    assert(result.0 ==> !(step is Completed));
    assert(result.0 && step is Failed ==> result.1 == Some(index));
    assert(!result.0 || !(step is Failed) ==> result.1 == prior);
}

}
