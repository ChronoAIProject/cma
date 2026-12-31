use cma_core_store::agent_lifecycle_operations::writes::rules::*;
use cma_types::StoreError;
use vstd::prelude::*;

verus! {

fn a_lost_claim_writes_nothing() {
    let one = claimed_write(1);
    let none = claimed_write(0);
    let two = claimed_write(2);
    assert(one is Ok && none == Err::<(), StoreError>(StoreError::RevisionConflict { expected: 0, actual: 1 }) && two is Err); // checks lifecycle_write_rule with lifecycle_writes_client::a_lost_claim_writes_nothing in lifecycle_writes::a_lost_claim_writes_nothing
}

fn a_retry_waits_longer_each_time() {
    let none = retry_delay_ms(0);
    let first = retry_delay_ms(1);
    let second = retry_delay_ms(2);
    let third = retry_delay_ms(3);
    let fourth = retry_delay_ms(4);
    let last = retry_delay_ms(5);
    assert(none == 5_000 && first == 5_000 && second == 10_000 && third == 20_000 && fourth == 40_000 && last == 60_000); // checks lifecycle_retry_rule with lifecycle_writes_client::a_retry_waits_longer_each_time in lifecycle_writes::a_retry_waits_longer_each_time
}

fn a_quota_refusal_is_retried_twice() {
    let first = quota_retry(None);
    let second = quota_retry(Some(1));
    let third = quota_retry(Some(2));
    let zero = quota_retry(Some(0));
    assert(first == Some(QuotaRetry { delay_ms: 5_000, refusals: 1 }) && second == Some(QuotaRetry { delay_ms: 10_000, refusals: 2 }) && third is None && zero is None); // checks lifecycle_quota_rule with lifecycle_writes_client::a_quota_refusal_is_retried_twice in lifecycle_writes::a_quota_refusal_is_retried_twice
}

fn the_ready_budget_only_shrinks() {
    let whole = ready_budget_ms(700_000, 100_000);
    let above = ready_budget_ms(700_001, 100_000);
    let part = ready_budget_ms(700_000, 100_001);
    let past = ready_budget_ms(100_000, 700_000);
    assert(whole == 600_000 && above == 600_000 && part == 599_999 && past == 0); // checks lifecycle_budget_rule with lifecycle_writes_client::the_ready_budget_only_shrinks in lifecycle_writes::the_ready_budget_only_shrinks
}

fn one_write_takes_two_observations_at_most() {
    let none = observations_fit(0);
    let one = observations_fit(1);
    let two = observations_fit(2);
    let three = observations_fit(3);
    assert(!none && one && two && !three); // checks lifecycle_observations_rule with lifecycle_writes_client::one_write_takes_two_observations_at_most in lifecycle_writes::one_write_takes_two_observations_at_most
}

fn each_transition_is_recorded_once() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ready"); }
    let running = EventFacts { phase: "a", status: "bb", sequence: 1 };
    let ready = EventFacts { phase: "bb", status: "ready", sequence: 2 };
    let known = [running, ready];
    let known: &[EventFacts<'_>] = &known;
    assert(known@[0] == running && known@[1] == ready);
    let same = progress_recorded(known, "a", "bb");
    let after = progress_recorded(known, "bb", "bb");
    let next = progress_recorded(known, "a", "ready");
    assert(records_progress(known@[0], "a", "bb") && records_progress(known@[1], "bb", "bb"));
    assert(same && after && !next); // checks lifecycle_progress_rule with lifecycle_writes_client::each_transition_is_recorded_once in lifecycle_writes::each_transition_is_recorded_once
}

fn new_events_follow_the_highest_number() {
    let low = EventFacts { phase: "a", status: "a", sequence: 3 };
    let high = EventFacts { phase: "a", status: "a", sequence: 7 };
    let known = [low, high, low];
    let known: &[EventFacts<'_>] = &known;
    assert(known@[0] == low && known@[1] == high && known@[2] == low);
    let highest = highest_sequence(known);
    let empty: [EventFacts<'_>; 0] = [];
    let none = highest_sequence(&empty);
    assert(highest == 7 && none == 0); // checks lifecycle_highest_rule with lifecycle_writes_client::new_events_follow_the_highest_number in lifecycle_writes::new_events_follow_the_highest_number
}

fn the_numbers_end_with_the_signed_range() {
    let first = next_sequence(0);
    let last = next_sequence(9223372036854775806);
    let none = next_sequence(9223372036854775807);
    assert(first == Some(1u64) && last == Some(9223372036854775807u64) && none is None); // checks lifecycle_sequence_rule with lifecycle_writes_client::the_numbers_end_with_the_signed_range in lifecycle_writes::the_numbers_end_with_the_signed_range
}

}
