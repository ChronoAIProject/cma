verus! {

pub open spec fn retry_cap(base_ns: int) -> int {
    if base_ns >= 300 * RETRY_SECOND_NS { base_ns } else { 300 * RETRY_SECOND_NS }
}

pub open spec fn retry_factor(attempts: u32) -> int {
    seq![1int, 2, 4, 8, 16][if attempts >= 4 { 4 } else { attempts as int }]
}

pub open spec fn retry_backoff_delay(base_ns: u128, attempts: u32) -> int {
    let scaled = base_ns as int * retry_factor(attempts);
    let cap = retry_cap(base_ns as int);
    if scaled <= cap { scaled } else { cap }
}

pub open spec fn work_retry_backoff_result(base_ns: u128, attempts: u32, delay: u128) -> bool {
    delay as int == retry_backoff_delay(base_ns, attempts)
}

pub open spec fn should_park_retry(maintenance: bool, external: bool, attempts: u32) -> bool {
    maintenance && ((external && attempts >= 3) || (!external && attempts >= 12))
}

pub open spec fn retry_policy_delay(
    maintenance: bool, external: bool, attempts: u32, base_ns: u128,
) -> int {
    let probe = if base_ns >= RETRY_PROBE_NS { base_ns } else { RETRY_PROBE_NS };
    let index = if maintenance { attempts } else if attempts < 2 { 0 } else { (attempts - 2) as u32 };
    if should_park_retry(maintenance, external, attempts) { probe as int }
    else { retry_backoff_delay(base_ns, index) }
}

pub open spec fn work_retry_pacing_result(
    maintenance: bool, external: bool, attempts: u32, base_ns: u128, decision: WorkRetryPacing,
) -> bool {
    &&& decision.parked == should_park_retry(maintenance, external, attempts)
    &&& decision.delay_ns as int == retry_policy_delay(maintenance, external, attempts, base_ns)
}

pub open spec fn agent_retry_pacing_result(
    status: AgentStatus, failure: &str, hold_classes: [&str; 2], external: bool,
    enabled: bool, attempts: u32, base_ns: u128, decision: WorkRetryPacing,
) -> bool {
    let hold = failure@ == hold_classes@[0]@ || failure@ == hold_classes@[1]@;
    let maintenance = status is Stopping || status is Deleting;
    let hold_base = if base_ns >= 30 * RETRY_SECOND_NS { base_ns }
        else { (30 * RETRY_SECOND_NS) as u128 };
    let minimum = if hold { retry_backoff_delay(hold_base, attempts) }
        else if status is Deleting { retry_backoff_delay(base_ns, attempts) }
        else { base_ns as int };
    let policy = retry_policy_delay(maintenance, external, attempts, base_ns);
    &&& decision.parked == (enabled && should_park_retry(maintenance, external, attempts))
    &&& decision.delay_ns as int == if enabled && policy > minimum { policy } else { minimum }
}

pub open spec fn cleanup_failure_action_result(
    observed: CleanupFailureObservation, action: CleanupFailureAction,
) -> bool {
    let replacement = observed matches CleanupFailureObservation::Unavailable(detail) && (
        detail@ == "bound runtime process was replaced; durable recovery is pending"@
        || detail@ == "retiring native runtime process was replaced"@
    );
    &&& (action is StaleFence <==> observed is StaleFence)
    &&& (action is StartupHold <==> observed is StartupHold)
    &&& (action is LedgerHold <==> observed is LedgerHold)
    &&& (action is ExternalRetry <==> replacement)
    &&& (action is Retry <==> (observed is Unavailable || observed is Other) && !replacement)
}

}
