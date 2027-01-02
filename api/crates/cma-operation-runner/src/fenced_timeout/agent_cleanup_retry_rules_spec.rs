verus! {

pub open spec fn cleanup_retry_renewal_matches(earlier: &ActiveOpLease, live: &ActiveOpLease) -> bool {
    let first = cma_sandbox_domain::lease::lease_facts(earlier);
    let next = cma_sandbox_domain::lease::lease_facts(live);
    &&& (next.0, next.1, next.2, next.3, next.4, next.6, next.7)
        == (first.0, first.1, first.2, first.3, first.4, first.6, first.7)
    &&& next.5 >= first.5
}

pub open spec fn cleanup_retry_custody_result<T>(
    admitted: &ActiveOpLease,
    current: Option<CleanupRetryRead<'_, T>>,
    result: CleanupRetryCustody<'_, T>,
) -> bool {
    let admitted_fence = cma_sandbox_domain::lease::lease_facts(admitted).2;
    let stale = current matches Some(row) && row.fence > admitted_fence;
    let qualifies = current matches Some(row) && row.fence <= admitted_fence
        && (row.lease matches Some(lease)
            && cleanup_retry_renewal_matches(admitted, lease));
    &&& (result is StaleFence <==> stale)
    &&& (result is Superseded <==> !stale && !qualifies)
    &&& (result is CheckMetadata <==> qualifies)
    &&& (result matches CleanupRetryCustody::CheckMetadata { agent, lease } ==>
        current matches Some(row) && row.agent == agent
            && (row.lease matches Some(retained) && *lease == *retained))
}

pub open spec fn cleanup_retry_metadata_result(
    claimed: CleanupAgentMetadata<'_>,
    current: CleanupAgentMetadata<'_>,
    holder: &str,
    now_ns: Option<i128>,
    result: Option<&ActiveOpLease>,
) -> bool {
    let available = (claimed.lease, current.lease, now_ns) matches (Some(initial), Some(live), Some(sample)) && {
        let original = cma_sandbox_domain::lease::lease_facts(initial);
        let held = cma_sandbox_domain::lease::lease_facts(live);
        original.7 is Executing
            && ((claimed.status is Stopping && original.1 is StopAgent)
                || (claimed.status is Deleting && original.1 is DeleteAgent))
            && current.revision >= claimed.revision
            && current.sequence >= claimed.sequence
            && held.4 == holder@
            && held.2 == current.fence
            && held.2 > 0
            && held.5 >= 0
            && (sample as int) < held.5 as int * 1_000_000
            && cleanup_retry_renewal_matches(initial, live)
    };
    &&& (result is Some <==> available)
    &&& (result matches Some(initial) ==> claimed.lease matches Some(lease) && *initial == *lease)
}

pub open spec fn cleanup_retry_delay_result(
    kind: MajorOpKind,
    runtime_hold: bool,
    configured_ns: u128,
    result: CleanupRetryDelay,
) -> bool {
    let minimum = runtime_hold && configured_ns < 30_000_000_000;
    let cap = !runtime_hold && kind is StopAgent && configured_ns > 1_000_000_000;
    &&& (result is RuntimeHoldMinimum <==> minimum)
    &&& (result is StopMaximum <==> cap)
    &&& (result is Configured <==> !minimum && !cap)
}

}
