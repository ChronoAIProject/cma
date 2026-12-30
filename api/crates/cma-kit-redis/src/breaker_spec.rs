verus! {

pub open spec fn bounded_millis_rule(elapsed: u128, result: u64) -> bool {
    &&& elapsed <= u64::MAX as u128 ==> result as int == elapsed as int
    &&& elapsed > u64::MAX as u128 ==> result == u64::MAX
}

pub open spec fn initial_retry_rule(result: Retry) -> bool {
    result.due_at == 0 && result.delay_ms == 250
}

pub open spec fn retry_after_failure_rule(now: u64, previous: u64, result: Retry) -> bool {
    let delay = if previous < 250 { 250int } else if previous > 2_000 { 2_000int } else { previous as int };
    let deadline = now as int + delay;
    &&& (deadline < u64::MAX as int ==> result.due_at as int == deadline)
    &&& (deadline >= u64::MAX as int ==> result.due_at == u64::MAX)
    &&& (delay < 1_000 ==> result.delay_ms as int == 2 * delay)
    &&& (delay >= 1_000 ==> result.delay_ms == 2_000)
}

pub open spec fn retry_due_rule(now: u64, due_at: u64, result: bool) -> bool {
    result <==> (due_at < u64::MAX && due_at <= now)
}

pub open spec fn may_publish_rule(
    remaining_ns: u128, now_ms: u64, due_at_ms: u64, result: bool,
) -> bool {
    result <==> (remaining_ns != 0 && due_at_ms < u64::MAX && due_at_ms <= now_ms)
}

pub open spec fn retry_wait_rule(now: u64, due_at: u64, result: Option<u64>) -> bool {
    &&& (result is Some) <==> (due_at < u64::MAX)
    &&& result is Some && now < due_at ==> now as int + result->Some_0 as int == due_at as int
    &&& result is Some && due_at <= now ==> result->Some_0 == 0
}

} // verus!
