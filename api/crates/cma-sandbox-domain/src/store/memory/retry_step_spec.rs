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

}
