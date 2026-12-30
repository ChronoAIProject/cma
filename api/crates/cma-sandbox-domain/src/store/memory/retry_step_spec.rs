use crate::store::runtime_activity::order::activity_order_rule;

verus! {

pub open spec fn lifecycle_retry_step_rule(
    tag: Option<&str>, kind: Option<&str>, result: LifecycleRetryStep,
) -> bool {
    let lifecycle = kind is Some && kind->0@ == "run_lifecycle_operation"@;
    let failed = tag is Some && tag->0@ == "work_step_failed"@;
    let completed = tag is Some && tag->0@ == "work_step_completed"@;
    &&& (result is Failed <==> lifecycle && failed)
    &&& (result is Completed <==> lifecycle && completed)
    &&& (result is Other <==> !(lifecycle && (failed || completed)))
}


pub open spec fn lifecycle_retry_selection_rule(
    admitted: &[u8], appended: &[u8], step: LifecycleRetryStep, index: usize, prior: Option<usize>,
    result: (bool, Option<usize>),
) -> bool {
    let included = activity_order_rule(appended, admitted, false)
        && !(step is Completed);
    let selected = included && step is Failed;
    &&& result.0 == included
    &&& (selected ==> result.1 == Some(index))
    &&& (!selected ==> result.1 == prior)
}

}
