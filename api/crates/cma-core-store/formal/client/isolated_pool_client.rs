use cma_core_store::transaction_terminal::isolated_pool_rules::{
    checkout_plan, epoch_build_source, epoch_record, handoff_retired_client,
    initial_factory_result, initial_pool_state, isolated_source, prebuild_epoch,
    retired_queue_plan, retired_reaper_runtime, retirement_access, rotation_plan, ClientSource,
    ReaperRuntime,
};
use vstd::prelude::*;

verus! {

pub fn initial_record_owns_only_the_isolated_client(epoch: u64, client: u64, reaper: u64) {
    let isolated = epoch_record(epoch, ClientSource::Isolated((client, reaper)));
    let borrowed = epoch_record::<u64, u64>(epoch, ClientSource::Fallback(client));
    assert(isolated.epoch == epoch && isolated.client == client && !isolated.retired && isolated.owns_client && isolated.reaper == Some(reaper)); // checks epoch_record_rule with initial_record_owns_only_the_isolated_client in isolated_epoch_record_keeps_client_and_reaper_custody
    assert(borrowed.epoch == epoch && borrowed.client == client && !borrowed.retired && !borrowed.owns_client && borrowed.reaper is None);
}

pub fn factory_dispatch_keeps_the_requested_epoch_and_source(epoch: u64, factory: u64, client: u64) {
    let isolated = ClientSource::<u64, u64>::Isolated(factory);
    let fallback = ClientSource::<u64, u64>::Fallback(client);
    let build = epoch_build_source(&isolated, epoch);
    let borrow = epoch_build_source(&fallback, epoch);
    assert((build matches ClientSource::Isolated((selected, id)) && *selected == factory && id == epoch) && (borrow matches ClientSource::Fallback((selected, id)) && *selected == client && id == epoch)); // checks epoch_build_source_rule with factory_dispatch_keeps_the_requested_epoch_and_source in isolated_epoch_build_preserves_the_selected_source
}

pub fn prebuild_is_only_epoch_one_and_requires_a_runtime() {
    let available = prebuild_epoch(true);
    let unavailable = prebuild_epoch(false);
    assert(available == Some(1u64) && unavailable is None); // checks prebuild_epoch_rule with prebuild_is_only_epoch_one_and_requires_a_runtime in isolated_pool_initial_state_follows_runtime_and_factory
}

pub fn preserve_the_original_prebuild_and_seed_exactly_one_successor(client: u64) {
    let ready = initial_pool_state(Some(client));
    let missing = initial_pool_state(None::<u64>);
    assert(ready.current == Some(client) && ready.next_epoch == 2 && missing.current is None && missing.next_epoch == 1); // checks initial_pool_state_rule with preserve_the_original_prebuild_and_seed_exactly_one_successor in isolated_pool_initial_state_follows_runtime_and_factory
}

pub fn fallback_never_marks_an_epoch() {
    let unowned = retirement_access(false);
    let owned = retirement_access(true);
    assert(unowned is LeaveFallback && owned is MarkOwned); // checks epoch_ownership_rule with fallback_never_marks_an_epoch in isolated_epoch_rotation_requires_live_owned_epoch
}

pub fn checkout_keeps_the_current_epoch_or_builds_at_the_exact_counter(next: u64) {
    let live = checkout_plan(Some(17u64), next);
    let missing = checkout_plan(None::<u64>, next);
    let max = checkout_plan(None::<u64>, u64::MAX);
    assert((live matches Ok(epoch) && epoch == 17) && (missing matches Err(plan) && plan.replacement == next && plan.next as int == if next == u64::MAX { next as int } else { next as int + 1 }) && (max matches Err(plan) && plan.replacement == u64::MAX && plan.next == u64::MAX)); // checks isolated_checkout_rule with checkout_keeps_the_current_epoch_or_builds_at_the_exact_counter in isolated_checkout_uses_the_current_epoch_or_exact_successor
}

pub fn a_reaper_may_receive_only_an_owned_retired_client() {
    let ready = handoff_retired_client(Some(true), true);
    let borrowed = handoff_retired_client(None, true);
    let live = handoff_retired_client(Some(false), true);
    let no_reaper = handoff_retired_client(Some(true), false);
    assert(ready && !borrowed && !live && !no_reaper); // checks retired_client_handoff_rule with a_reaper_may_receive_only_an_owned_retired_client in retired_client_handoff_requires_all_three_conditions
}

pub fn only_an_own_factory_builds_isolated_clients(factory: u64, client: u64) {
    let own = isolated_source(&ClientSource::<u64, u64>::Isolated(factory));
    let borrowed = isolated_source(&ClientSource::<u64, u64>::Fallback(client));
    assert(own && !borrowed); // checks isolated_source_rule with only_an_own_factory_builds_isolated_clients in isolated_sessions::only_a_pool_with_its_own_factory_uses_isolated_clients
}

pub fn reaper_caps_the_queue_at_128_and_claims_only_the_idle_worker() {
    let nearly_full = retired_queue_plan(127, false);
    let full = retired_queue_plan(128, true);
    let overfull = retired_queue_plan(129, false);
    assert(!nearly_full.evict_oldest && nearly_full.start_worker && full.evict_oldest && !full.start_worker && overfull.evict_oldest && overfull.start_worker); // checks retired_queue_rule with reaper_caps_the_queue_at_128_and_claims_only_the_idle_worker in retired_queue_uses_exact_capacity_and_worker_custody
}

pub fn rotation_keeps_the_exact_live_epoch_and_counter(active: u64, next: u64) {
    let fresh = rotation_plan(Some(active), active, next);
    let stale = rotation_plan(Some(3), 2, 5);
    let missing = rotation_plan(None, 2, 5);
    let max = rotation_plan(Some(3), 3, u64::MAX);
    assert((fresh matches Some(plan) && plan.replacement == next && plan.next as int == if next == u64::MAX { next as int } else { next as int + 1 }) && stale is None && missing is None && (max matches Some(plan) && plan.replacement == u64::MAX && plan.next == u64::MAX)); // checks isolated_epoch_rotation_rule with rotation_keeps_the_exact_live_epoch_and_counter in isolated_epoch_rotation_requires_live_owned_epoch
}

pub fn failed_initial_prebuild_keeps_its_original_error(epoch: u64, error: u64) {
    let ready = initial_factory_result::<u64, u64>(Some(Ok(epoch)));
    let failed = initial_factory_result::<u64, u64>(Some(Err(error)));
    let deferred = initial_factory_result::<u64, u64>(None);
    assert(ready == (Some(epoch), None) && failed == (None, Some(error)) && deferred == (None, None)); // checks initial_factory_result_rule with isolated_pool_client::failed_initial_prebuild_keeps_its_original_error in isolated_pool_initial_state_follows_runtime_and_factory
}

pub fn reaper_drains_only_after_a_failed_runtime_read(runtime: u64, error: u64) {
    let idle = retired_reaper_runtime::<u64, u64>(None);
    let worker = retired_reaper_runtime::<u64, u64>(Some(Ok(runtime)));
    let failed = retired_reaper_runtime::<u64, u64>(Some(Err(error)));
    assert(idle is Idle && (worker matches ReaperRuntime::Spawn(selected) && selected == runtime) && (failed matches ReaperRuntime::DrainWithoutWorker(original) && original == error)); // checks retired_reaper_runtime_rule with isolated_pool_client::reaper_drains_only_after_a_failed_runtime_read in no_runtime_reaper_keeps_the_failed_lookup
}

}
