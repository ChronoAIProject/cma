verus! {

pub open spec fn renewal_millis_rule(seconds: Option<u64>, result: Option<i64>) -> bool {
    &&& result is Some <==> (seconds matches Some(value) && value as int * 1_000 <= i64::MAX)
    &&& result matches Some(millis) ==> (seconds matches Some(value) && millis as int == value as int * 1_000)
}

pub open spec fn renewal_deadline_rule(short: bool, result: RenewalDeadline) -> bool {
    result is Short <==> short
}

pub open spec fn legacy_remaining_rule(remaining: i64, result: u64) -> bool {
    &&& result as int >= remaining
    &&& result as int == remaining || result == 0
}

pub open spec fn choose_time(operator: Seq<char>, left: int, right: int) -> int {
    if operator == "$min"@ {
        if left < right { left } else { right }
    } else if operator == "$max"@ {
        if left < right { right } else { left }
    } else {
        arbitrary()
    }
}

/// What MongoDB stores for this plan. A row without an expiry keeps the new one.
pub open spec fn planned_deadline(
    plan: DeadlinePlan, protocol: Option<Seq<char>>, stored: Option<int>, requested: int, now: int,
) -> int {
    let capped = match plan.cap {
        TermCap::Always => true,
        TermCap::Protocol(name) => protocol == Some(name@),
    };
    let next = if capped { choose_time(plan.capped@, requested, now + plan.term_seconds) } else { requested };
    match stored {
        Some(stored) => choose_time(plan.kept@, stored, next),
        None => next,
    }
}

/// The later of the stored expiry and the request. A short request and a row that already uses
/// the short protocol never pass the server time plus the term, unless the stored expiry does.
pub open spec fn deadline_plan_rule(short: bool, term_seconds: u64, plan: DeadlinePlan) -> bool {
    forall |protocol: Option<Seq<char>>, stored: Option<int>, requested: int, now: int| {
        let limited = short || protocol == Some("renewed_v1"@);
        let next = if limited && now + term_seconds < requested { now + term_seconds } else { requested };
        #[trigger] planned_deadline(plan, protocol, stored, requested, now)
            == (if stored matches Some(kept) && kept > next { stored->Some_0 } else { next })
    }
}

}
