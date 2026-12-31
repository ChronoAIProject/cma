verus! {

pub open spec fn visitor_quota_required_result(authority: WorkerLaunchAuthority, required: bool) -> bool {
    required == (authority is Visitor)
}

pub open spec fn visitor_quota_counter_result(observed: Option<i64>, result: Option<u32>) -> bool {
    match observed {
        None => result == Some(0u32),
        Some(used) => {
            &&& (result is Some) == (0 <= used <= u32::MAX as i64)
            &&& result is Some ==> result->0 as int == used as int
        },
    }
}

pub open spec fn visitor_quota_day_result(timestamp: u64, result: Option<VisitorQuotaDay>) -> bool {
    let day = (timestamp as int) / 86_400;
    let start = day * 86_400;
    let reset = start + 86_400;
    let expires = reset + 86_400;
    &&& (result is Some) == (expires <= u64::MAX as int)
    &&& result is Some ==> {
        &&& result->0.day == day
        &&& result->0.start == start
        &&& result->0.reset == reset
        &&& result->0.expires == expires
    }
}

pub open spec fn visitor_charge_result_spec(
    observed: Option<i64>, census: u64, limit: u32, result: VisitorChargeDecision,
) -> bool {
    let corrupt = observed is Some && observed->0 < 0;
    let used = if observed is Some && observed->0 as int > census as int {
        observed->0 as int
    } else {
        census as int
    };
    &&& (result is Corrupt) == corrupt
    &&& (result is AtLimit) == (!corrupt && used >= limit as int)
    &&& match result {
        VisitorChargeDecision::Charge { next, exists } => {
            &&& next as int == used + 1
            &&& exists == (observed is Some)
        },
        _ => true,
    }
}

}
