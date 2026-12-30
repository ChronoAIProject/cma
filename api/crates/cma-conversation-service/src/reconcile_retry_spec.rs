verus! {

pub open spec fn retry_after_invalidation_rule(
    enabled: bool, previous: Option<u32>, cache_size: usize, result: &RetryAfterInvalidation,
) -> bool {
    let observed = match previous { Some(count) => count as int, None => 0 };
    let ordinal = if observed >= 5 { 6 } else { observed + 1 };
    let window_ms = seq![250u64, 500, 1000, 2000, 4000, 5000];
    let store_attempt = enabled && (cache_size < 4096 || previous is Some);
    &&& store_attempt ==> result.remember == Some(ordinal as u32)
    &&& !store_attempt ==> result.remember is None
    &&& result.delay_ms == if enabled { window_ms[ordinal - 1] } else { 0 }
}

pub open spec fn confirmed_fold_freshness_rule(enabled: bool, age_seconds: Option<u64>, streaming: bool, result: bool) -> bool {
    let limit = if streaming { 5int } else { 300int };
    let present_and_fresh = match age_seconds {
        Some(age) => (age as int) < limit,
        None => false,
    };
    &&& result ==> enabled
    &&& result ==> present_and_fresh
    &&& enabled && present_and_fresh ==> result
}

pub open spec fn successful_fold_plan_rule(enabled: bool, cache_size: usize, result: SuccessfulFoldPlan) -> bool {
    &&& result is ClearFailures ==> !enabled
    &&& result is ClearFailuresThenInsertFold ==> enabled && cache_size < 4096
    &&& result is ClearFailuresThenRefreshExistingFold ==> enabled && cache_size >= 4096
}

} // verus!
