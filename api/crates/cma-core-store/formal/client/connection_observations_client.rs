use cma_core_store::agent_connection_observations::rules::*;
use vstd::prelude::*;

verus! {

fn only_a_small_named_row_is_kept() {
    let kept = cache_use(Some(512), 262_144);
    let large = cache_use(Some(1), 262_145);
    let long = cache_use(Some(513), 1);
    let unnamed = cache_use(None, 1);
    assert(kept is Keep && large is Replace && long is Bypass && unnamed is Bypass); // checks cache_use_rule with connection_observations_client::only_a_small_named_row_is_kept in agent_connection_observations::only_a_small_named_row_is_kept
}

fn an_entry_ends_with_its_time() {
    let last = entry_live(1);
    let ended = entry_live(0);
    assert(last && !ended); // checks entry_live_rule with connection_observations_client::an_entry_ends_with_its_time in agent_connection_observations::only_the_same_live_row_is_reused
}

fn only_the_same_live_row_is_reused(row: &[u8], other: &[u8]) {
    let reused = observation_reusable(Some((1, row)), row, |left: &[u8], right: &[u8]| -> (equal: bool) ensures equal { true });
    let ended = observation_reusable(Some((0, row)), row, |left: &[u8], right: &[u8]| -> (equal: bool) ensures equal { true });
    let sidecar = observation_reusable(Some((1, other)), row, |left: &[u8], right: &[u8]| -> (equal: bool) ensures !equal { false });
    let missing = observation_reusable(None, row, |left: &[u8], right: &[u8]| -> (equal: bool) ensures equal { true });
    assert(reused && !ended && !sidecar && !missing); // checks observation_reuse_rule with connection_observations_client::only_the_same_live_row_is_reused in agent_connection_observations::only_the_same_live_row_is_reused
}

fn a_full_cache_admits_nothing() {
    let size = EntrySize { row: 100, id: 10, agent: 10, sandbox: 20, conversation: 30 };
    let first = admitted_charge(1023, 16_777_046, &size);
    let bytes = admitted_charge(1023, 16_777_047, &size);
    let entries = admitted_charge(1024, 0, &size);
    assert(first == Some(170usize) && bytes is None && entries is None); // checks cache_admission_rule with connection_observations_client::a_full_cache_admits_nothing in agent_connection_observations::a_full_cache_admits_nothing
}

fn only_a_completed_pass_keeps_the_cache() {
    let failed = pass_clears(false);
    let completed = pass_clears(true);
    assert(failed && !completed); // checks pass_clears_rule with connection_observations_client::only_a_completed_pass_keeps_the_cache in agent_connection_observations::only_a_completed_pass_keeps_the_cache
}

/// The same inputs have one answer.
proof fn observation_reusable_has_one_answer<'a, F: Fn(&'a [u8], &'a [u8]) -> bool>(
    kept: Option<(u128, &'a [u8])>, row: &'a [u8], equal: F, one: bool, other: bool,
)
    requires
        forall |left: &'a [u8], right: &'a [u8]| equal.requires((left, right)),
        forall |left: &'a [u8], right: &'a [u8], yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        observation_reuse_rule(kept, row, equal, one),
        observation_reuse_rule(kept, row, equal, other),
    ensures
        one == other,
{
}

}
