verus! {

pub open spec fn reclaimer_confirmation_rule(
    retained_uid: &str,
    observed: Option<Option<&str>>,
    result: ReclaimerConfirmation,
) -> bool {
    let has_uid = observed is Some && observed->Some_0 is Some
        && observed->Some_0->Some_0@.len() > 0;
    let original_remains = has_uid && observed->Some_0->Some_0@ == retained_uid@;
    &&& (result is Absent) <==> (observed is None || (has_uid && !original_remains))
    &&& (result is MissingUid) <==> (observed is Some && !has_uid)
    &&& (result is WaitForOriginal) <==> original_remains
}

}
