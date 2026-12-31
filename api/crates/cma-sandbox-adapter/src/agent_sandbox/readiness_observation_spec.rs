verus! {

pub open spec fn readiness_pending_rule<T, E>(read: &Result<Option<T>, E>, result: bool) -> bool {
    result == (read is Ok && read->Ok_0 is None)
}

pub open spec fn readiness_timeout_rule<R>(observed: bool, pending: R, timed_out: R, result: R) -> bool {
    &&& observed ==> result == pending
    &&& !observed ==> result == timed_out
}

}
