use cma_sandbox_ops::outbox_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_outbox_deadline_rule(at: i64, duration: u128) {
    let deadline = outbox_deadline(at, duration);
    assert(deadline >= at);
    let ordinary = outbox_deadline(10, 20);
    assert(ordinary == 30);
    let saturated = outbox_deadline(i64::MAX - 1, 2);
    assert(saturated == i64::MAX);
    let huge = outbox_deadline(-10, u128::MAX);
    assert(huge == i64::MAX - 10); // checks outbox_deadline_rule with outbox_client::check_outbox_deadline_rule in outbox_worker::outbox_deadline_rule
}

pub fn check_outbox_remaining_rule(until: i64, at: i64) {
    let result = outbox_remaining(until, at);
    assert(result <= i64::MAX);
    let ordinary = outbox_remaining(5, 1);
    assert(ordinary == 4);
    let huge = outbox_remaining(i64::MAX, i64::MIN);
    assert(huge == i64::MAX as u64);
    let expired = outbox_remaining(3, 4);
    assert(expired == 0); // checks outbox_remaining_rule with outbox_client::check_outbox_remaining_rule in outbox_worker::outbox_remaining_rule
}

pub fn check_outbox_effect_budget_rule(until: i64, at: i64) {
    let result = outbox_effect_budget(until, at);
    assert(result <= 20_000);
    let expired = outbox_effect_budget(9, 10);
    assert(expired == 0);
    let short = outbox_effect_budget(10_000, 1);
    assert(short == 9_999);
    let capped = outbox_effect_budget(30_000, 0);
    assert(capped == 20_000); // checks outbox_effect_budget_rule with outbox_client::check_outbox_effect_budget_rule in outbox_worker::outbox_effect_budget_rule
}

pub fn check_outbox_retry_delay_rule(attempts: u64) {
    let delay = outbox_retry_delay(attempts);
    assert(1 <= delay <= 60);
    let initial = outbox_retry_delay(0);
    assert(initial == 1);
    let later = outbox_retry_delay(u64::MAX);
    assert(later == 60); // checks outbox_retry_delay_rule with outbox_client::check_outbox_retry_delay_rule in outbox_worker::outbox_retry_delay_rule
}

pub fn check_outbox_claim_live_rule(at: i64, expiry: i64) {
    let live = outbox_claim_live(at, expiry);
    assert(at < expiry ==> live);
    assert(at > expiry ==> !live);
    let before = outbox_claim_live(9, 10);
    assert(before);
    let exact = outbox_claim_live(10, 10);
    assert(!exact); // checks outbox_claim_live_rule with outbox_client::check_outbox_claim_live_rule in outbox_worker::outbox_claim_live_rule
}

pub fn check_outbox_settlement_elapsed_rule(settled: bool, started: i64, finished: i64) {
    let elapsed = outbox_settlement_elapsed(settled, started, finished);
    assert(settled ==> elapsed.is_some());
    let applied = outbox_settlement_elapsed(true, 10, 20);
    assert(applied == Some(10u64));
    let backwards = outbox_settlement_elapsed(true, 20, 10);
    assert(backwards == Some(0u64));
    let superseded = outbox_settlement_elapsed(false, 10, 20);
    assert(superseded.is_none()); // checks outbox_settlement_elapsed_rule with outbox_client::check_outbox_settlement_elapsed_rule in outbox_worker::outbox_settlement_elapsed_rule
}

pub fn check_outbox_poll_seconds_rule() {
    let busy = outbox_poll_seconds(false);
    assert(busy == 1);
    let idle = outbox_poll_seconds(true);
    assert(idle == 10); // checks outbox_poll_seconds_rule with outbox_client::check_outbox_poll_seconds_rule in outbox_worker::outbox_poll_seconds_rule
}

pub fn check_outbox_pass_report_rule(elapsed: u64) {
    let applied = outbox_pass_report(Ok::<Option<u64>, u8>(Some(elapsed)));
    assert(applied == OutboxPassReport::Settled(elapsed)); // checks outbox_pass_report_rule with outbox_client::check_outbox_pass_report_rule in outbox_worker::outbox_pass_preserves_scope_order_and_settlement_wake
    let unchanged = outbox_pass_report(Ok::<Option<u64>, u8>(None));
    assert(unchanged == OutboxPassReport::Quiet);
    let failed = outbox_pass_report(Err::<Option<u64>, u8>(1));
    assert(failed == OutboxPassReport::ClaimWriteFailed);
}

pub fn check_outbox_due_batch_rule(count: usize) {
    let batch = outbox_due_batch(count);
    assert((batch == DueBatch::Due) == (count > 0)); // checks outbox_due_batch_rule with outbox_client::check_outbox_due_batch_rule in outbox_worker::outbox_pass_preserves_scope_order_and_settlement_wake
    let none = outbox_due_batch(0);
    assert(none == DueBatch::Idle);
    let one = outbox_due_batch(1);
    assert(one == DueBatch::Due);
}
}
