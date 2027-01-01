use cma_usage::completeness_contract::Basis;
use cma_usage::completeness_outcomes::{
    outcome_write, retry_delay, Outcome, RetryWrite, StoredAttempt,
};
use vstd::prelude::*;

verus! {

pub fn check_retry_delay() {
    let first = retry_delay(1);
    assert(first == 120); // checks retry_delay_rule as completeness_retry_delay with check_retry_delay in completeness_outcomes::tests::retained_outcome_preserves_retry_actions
    let negative = retry_delay(i64::MIN);
    assert(negative == 60);
    let below_cap = retry_delay(5);
    assert(below_cap == 1920);
    let capped = retry_delay(i64::MAX);
    assert(capped == 3600);
}

pub fn check_outcome_write() {
    let staged = outcome_write(StoredAttempt::NoRow, Basis::Allocated, Outcome::Staged);
    assert(staged.is_some());
    let staged = staged.unwrap();
    assert(staged.upsert && staged.attempts == 1 && staged.reason.is_none()); // checks outcome_write_rule as completeness_outcome_write with check_outcome_write in completeness_outcomes::tests::retained_outcome_preserves_retry_actions
    assert(staged.status@ == "staged"@ && staged.retry is Delete);

    let retry = outcome_write(StoredAttempt::Row(Some(4)), Basis::Allocated, Outcome::Retry("late")).unwrap();
    assert(!retry.upsert && retry.attempts == 5);
    assert(retry.status@ == "pending"@);
    assert(retry.retry matches RetryWrite::Schedule { delay_seconds } && delay_seconds == 1920);

    let held = outcome_write(StoredAttempt::Row(None), Basis::Measured, Outcome::Held("held")).unwrap();
    assert(!held.upsert && held.attempts == 1 && held.retry is Leave);
    let exhausted = outcome_write(StoredAttempt::Row(Some(i64::MAX)), Basis::Measured, Outcome::Staged);
    assert(exhausted.is_none());
}

}
