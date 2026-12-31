verus! {

pub open spec fn suggestion_status_now_rule(status: SuggestionStatus, current: bool, shown: SuggestionStatus) -> bool {
    &&& current ==> shown == status
    &&& !current ==> shown is Expired
}

pub open spec fn suggestion_publishes_set_rule(status: SuggestionStatus, publishes: bool) -> bool {
    publishes <==> status is Ready
}

pub open spec fn suggestion_overdue(status: SuggestionStatus, times: SuggestionTimes, now_ms: u64) -> bool {
    status is Running && times.deadline_ms is Some && times.deadline_ms->0 <= now_ms
}

/// Pending work that a worker may still start.
pub open spec fn suggestion_startable(times: SuggestionTimes, now_ms: u64, current: bool, same_strategy: bool) -> bool {
    current && same_strategy && now_ms - times.created_at_ms <= 120_000
}

pub open spec fn suggestion_claim_rule(
    status: SuggestionStatus, times: SuggestionTimes, now_ms: u64, current: bool, same_strategy: bool, claim: SuggestionClaim,
) -> bool {
    &&& claim is Claimed <==> status is Pending && suggestion_startable(times, now_ms, current, same_strategy)
    &&& claim is Expired <==> status is Pending && !suggestion_startable(times, now_ms, current, same_strategy)
    &&& claim is Interrupted <==> suggestion_overdue(status, times, now_ms)
    &&& claim matches SuggestionClaim::Claimed { deadline_ms } ==>
        deadline_ms == if now_ms + 70_000 <= u64::MAX { now_ms + 70_000 } else { u64::MAX as int }
    &&& claim matches SuggestionClaim::Interrupted { elapsed_ms } ==>
        elapsed_ms == if times.started_at_ms is Some && times.started_at_ms->0 <= now_ms { now_ms - times.started_at_ms->0 } else { 0 }
}

}
