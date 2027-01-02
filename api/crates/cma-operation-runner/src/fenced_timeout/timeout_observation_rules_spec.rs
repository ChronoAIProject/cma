verus! {

pub open spec fn timed_effect_rule<T, E>(
    observed: Result<T, E>,
    now: i64,
    deadline: i64,
    result: TimedEffect<T>,
) -> bool {
    &&& (result is LookAgain <==> observed is Err && now < deadline)
    &&& (result is Deadline <==> observed is Err && now >= deadline)
    &&& (result matches TimedEffect::Observed(reply) ==> observed == Ok(reply))
}

pub open spec fn custody_clock_rule<E>(
    now: Result<i64, E>,
    deadline: i64,
    result: CustodyClock,
) -> bool {
    &&& (result is LookAgain <==> now is Err)
    &&& (result is Expired <==> (now matches Ok(sample) && sample >= deadline))
    &&& (result matches CustodyClock::Wait(ms) ==> (now matches Ok(sample) && sample < deadline
        && ms as int == if deadline as int - sample as int > i64::MAX as int {
            i64::MAX as int
        } else {
            deadline as int - sample as int
        }))
}

} // verus!
