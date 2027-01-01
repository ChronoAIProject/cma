verus! {

pub open spec fn outbox_attempt_error_tag_rule(error: AttemptError, tag: &str) -> bool {
    ||| error is Unavailable && tag@ == "unavailable"@
    ||| error is ReauthorizationRequired && tag@ == "reauthorization_required"@
    ||| error is AuthorityMismatch && tag@ == "authority_mismatch"@
    ||| error is ProofUnavailable && tag@ == "proof_unavailable"@
    ||| error is InvalidPayload && tag@ == "invalid_payload"@
    ||| error is InvalidEnvelope && tag@ == "invalid_envelope"@
    ||| error is CounterExhausted && tag@ == "counter_exhausted"@
}

pub open spec fn outbox_deadline_rule(at_ms: i64, duration_ms: u128, result: i64) -> bool {
    let limit = i64::MAX as int;
    let duration = if duration_ms > limit { limit } else { duration_ms as int };
    let sum = at_ms + duration;
    &&& result <= sum
    &&& (result == sum || result == limit)
}

pub open spec fn outbox_remaining_rule(until_ms: i64, at_ms: i64, result: u64) -> bool {
    let gap = until_ms - at_ms;
    &&& result <= i64::MAX
    &&& (gap <= 0 ==> result == 0)
    &&& (0 < gap <= i64::MAX ==> result == gap)
    &&& (i64::MAX < gap ==> result == i64::MAX)
}

pub open spec fn outbox_effect_budget_rule(expires_ms: i64, at_ms: i64, result: u64) -> bool {
    let gap = expires_ms - at_ms;
    &&& result <= 20_000
    &&& (gap <= 0 ==> result == 0)
    &&& (0 < gap < 20_000 ==> result == gap)
    &&& (20_000 <= gap ==> result == 20_000)
}

pub open spec fn outbox_retry_delay_rule(attempts: u64, result: u64) -> bool {
    match result {
        1 => attempts == 0,
        2 => attempts == 1,
        5 => attempts == 2,
        15 => attempts == 3,
        30 => attempts == 4,
        60 => attempts >= 5,
        _ => false,
    }
}

pub open spec fn outbox_claim_live_rule(at_ms: i64, expires_ms: i64, result: bool) -> bool {
    result <==> at_ms < expires_ms
}

pub open spec fn outbox_settlement_elapsed_rule(settled: bool, started_ms: i64, finished_ms: i64, result: Option<u64>) -> bool {
    let gap = finished_ms - started_ms;
    &&& result.is_some() == settled
    &&& (settled && gap <= 0 ==> result == Some(0u64))
    &&& (settled && 0 < gap <= i64::MAX ==> result == Some(gap as u64))
    &&& (settled && i64::MAX < gap ==> result == Some(i64::MAX as u64))
}

pub open spec fn outbox_poll_seconds_rule(idle: bool, result: u64) -> bool {
    (idle && result == 10) || (!idle && result == 1)
}


pub open spec fn outbox_pass_report_rule<T, E>(
    result: Result<Option<T>, E>, report: OutboxPassReport<T>,
) -> bool {
    match report {
        OutboxPassReport::Settled(elapsed) => result == Ok(Some(elapsed)),
        OutboxPassReport::ClaimWriteFailed => result is Err,
        OutboxPassReport::Quiet => result == Ok(None),
    }
}

pub open spec fn outbox_due_batch_rule(count: usize, batch: DueBatch) -> bool {
    (batch is Due) <==> (count > 0)
}

}
