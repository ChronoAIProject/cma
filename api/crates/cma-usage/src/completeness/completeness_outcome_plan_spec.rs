verus! {

pub open spec fn retry_delay_rule(attempts: i64, seconds: i64) -> bool {
    &&& (attempts <= 0 ==> seconds == 60)
    &&& (attempts == 1 ==> seconds == 120)
    &&& (attempts == 2 ==> seconds == 240)
    &&& (attempts == 3 ==> seconds == 480)
    &&& (attempts == 4 ==> seconds == 960)
    &&& (attempts == 5 ==> seconds == 1920)
    &&& (attempts >= 6 ==> seconds == 3600)
}

pub open spec fn outcome_retry_rule(basis: Basis, outcome: Outcome<'_>, attempts: i64, retry: RetryWrite) -> bool {
    match retry {
        RetryWrite::Leave => basis is Measured,
        RetryWrite::Delete => basis is Allocated && !(outcome is Retry),
        RetryWrite::Schedule { delay_seconds } => basis is Allocated && outcome is Retry
            && retry_delay_rule(attempts, delay_seconds),
    }
}

pub open spec fn outcome_write_rule(previous: StoredAttempt, basis: Basis, outcome: Outcome<'_>, result: Option<OutcomeWrite<'_>>) -> bool {
    let attempts = match previous {
        StoredAttempt::Row(Some(value)) => value as int + 1,
        _ => 1,
    };
    match result {
        None => attempts > i64::MAX,
        Some(write) => {
            &&& write.attempts as int == attempts
            &&& write.upsert == (previous is NoRow)
            &&& outcome_retry_rule(basis, outcome, write.attempts, write.retry)
            &&& match outcome {
                Outcome::Staged => write.status@ == "staged"@ && write.reason is None,
                Outcome::Retry(reason) => write.status@ == "pending"@ && write.reason == Some(reason),
                Outcome::Held(reason) => write.status@ == "held"@ && write.reason == Some(reason),
            }
        },
    }
}

}
