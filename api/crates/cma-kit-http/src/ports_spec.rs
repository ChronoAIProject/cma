verus! {

pub open spec fn read_wait_advances_rule(previous: usize, current: Option<usize>, result: bool) -> bool {
    !result <==> (current == None || current == Some(previous))
}

pub open spec fn response_limit_rule(exact: Option<usize>, upper: Option<usize>, cap: usize, result: Option<usize>) -> bool {
    &&& (result is None) <==> (exact is Some && exact->Some_0 > cap)
    &&& (result is Some) ==> {
        let bytes = result->Some_0;
        &&& bytes <= cap
        &&& (exact is Some) ==> bytes == exact->Some_0
        &&& (exact is None && upper is Some) ==> {
            &&& bytes <= upper->Some_0
            &&& bytes == cap || bytes == upper->Some_0
        }
        &&& (exact is None && upper is None) ==> bytes == cap
    }
}

pub open spec fn response_permits_rule(size: usize, unit: usize, held: usize, result: Option<usize>) -> bool {
    &&& (result is None) <==> (unit == 0)
    &&& (result is Some) ==> {
        let additional = result->Some_0 as int;
        let total = held as int + additional;
        &&& size == 0 ==> additional == 0
        &&& size > 0 ==> size as int <= total * unit as int
        &&& additional > 0 ==> (total - 1) * (unit as int) < size as int
    }
}

pub open spec fn header_rewrite_rule<T>(value: Option<T>, result: HeaderRewrite<T>) -> bool {
    &&& (result is Remove) <==> (value is None)
    &&& (value is Some) ==> result == HeaderRewrite::Replace(value->Some_0)
}

pub open spec fn window_reservation_rule(active: u64, requested: u64, current: u32, limit: u32, result: WindowReservationPlan) -> bool {
    let used = if active == requested { current as int } else { 0 };
    &&& (result.reset is None) <==> (active == requested)
    &&& (result.reset is Some) ==> result.reset->Some_0 == requested
    &&& (result.count is None) <==> (used >= limit as int)
    &&& (result.count is Some) ==> result.count->Some_0 as int == used + 1
}

pub open spec fn window_release_rule(reserved: u64, active: u64, count: Option<u32>, result: WindowRelease) -> bool {
    &&& (result is Keep) <==> (reserved != active || count is None)
    &&& (result is Remove) <==> (reserved == active && (count == Some(0) || count == Some(1)))
    &&& match result {
        WindowRelease::Replace(remaining) => count is Some && remaining as int + 1 == count->Some_0 as int,
        _ => true,
    }
}

pub open spec fn local_charge_rule(local: Result<(), u64>, result: LocalCharge) -> bool {
    match result {
        LocalCharge::Continue => local is Ok,
        LocalCharge::Refuse(wait) => local == Err(wait),
    }
}

pub open spec fn cooldown_plan_rule(seconds: Option<u64>, known: bool, occupied: usize, maximum: usize, result: CooldownPlan) -> bool {
    &&& (result is Hold) <==> (seconds is None && (known || occupied < maximum))
    &&& (result is Capacity) <==> (seconds is None && !known && occupied >= maximum)
    &&& (result is Limited) <==> (seconds is Some)
    &&& match result {
        CooldownPlan::Limited(wait) => wait as int == if seconds->Some_0 == u64::MAX {
            u64::MAX as int
        } else {
            seconds->Some_0 as int + 1
        },
        _ => true,
    }
}

pub open spec fn deadline_completion_rule<T, E>(completion: Option<Result<T, E>>, elapsed: bool, result: Result<T, CompletionRefusal<E>>) -> bool {
    match result {
        Ok(value) => !elapsed && completion == Some(Ok(value)),
        Err(CompletionRefusal::Rejected(error)) => completion == Some(Err(error)),
        Err(CompletionRefusal::Deadline) => completion is None
            || (elapsed && completion is Some && completion->Some_0 is Ok),
    }
}

}
