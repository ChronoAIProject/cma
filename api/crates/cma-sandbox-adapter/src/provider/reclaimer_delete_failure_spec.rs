verus! {

pub open spec fn reclaimer_delete_failure_rule(
    status: Option<(u16, &str)>,
    attempt: usize,
    allowed_attempts: usize,
    result: ReclaimerDeleteFailure,
) -> bool {
    let absent = status is Some && status->Some_0.1@ == "NotFound"@;
    let retry = status is Some && status->Some_0.0 == 409 && !absent
        && (attempt as int) + 1 < allowed_attempts as int;
    &&& (result is ConfirmedAbsent) <==> absent
    &&& (result is Refresh) <==> retry
    &&& (result is Refuse) <==> (!absent && !retry)
}

}
