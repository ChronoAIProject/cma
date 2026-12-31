verus! {
pub open spec fn retired_purge_count_rule(outcome: RetiredPurgeOutcome, result: usize) -> bool {
    result <= 1 && (result == 0 <==> outcome is Deferred)
}

pub open spec fn remember_purge_failure_rule(
    failure: PurgeFailure,
    saw_error: bool,
    result: bool,
) -> bool {
    !result <==> (saw_error || failure is Conflict || failure is NotFound)
}
}
