use cma_core_store::sandbox_storage::runtime_route::rules::Backend;
use cma_core_store::sandbox_storage::runtime_selection::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_held_generation() {
    let own = held_generation(Some(7), 9);
    let highest = held_generation(None, 9);
    let first = held_generation(None, 0);
    assert(own == 7 && highest == 9 && first == 1); // checks held_generation_rule with runtime_selection_client::check_held_generation in runtime_selection::a_runtime_without_a_generation_has_the_highest_one
}

pub fn check_allocation_route() {
    let held = Some(HeldRuntime { generation: Some(3), backend: Backend::AgentSandbox });
    let own = allocation_route(held, 9, 3, true);
    let older = allocation_route(held, 9, 4, true);
    let pending = allocation_route(None, 9, 9, true);
    let settled = allocation_route(None, 9, 9, false);
    let next = allocation_route(None, 9, 10, true);
    assert(own == AllocationRoute::Held(Backend::AgentSandbox) && older is Superseded && pending is AskMigration && settled is Default && next is Default); // checks allocation_route_rule with runtime_selection_client::check_allocation_route in runtime_selection::the_held_runtime_decides_before_the_generation_is_compared
}

pub fn check_unmigrated_backend() {
    let before = unmigrated_backend(false, Backend::AgentSandbox);
    let after = unmigrated_backend(true, Backend::AgentSandbox);
    assert(before is Opensandbox && after is AgentSandbox); // checks unmigrated_backend_rule with runtime_selection_client::check_unmigrated_backend in runtime_selection::a_retained_generation_stays_on_opensandbox_until_the_receipt
}

pub fn check_retained_route_target() {
    let held = Some(HeldRuntime { generation: None, backend: Backend::AgentSandbox });
    let kept = retained_route_target(held, 4, true, true, SandboxStatus::Retired);
    let compatible = retained_route_target(None, 4, false, true, SandboxStatus::Retired);
    let open = retained_route_target(None, 0, true, false, SandboxStatus::Active);
    let retired = retained_route_target(None, 4, true, false, SandboxStatus::Retired);
    let started = retained_route_target(None, 4, true, true, SandboxStatus::Active);
    assert(kept == Some((4u64, Some(Backend::AgentSandbox))) && compatible == Some((4u64, Some(Backend::Opensandbox))) && open == Some((1u64, None::<Backend>)) && retired is None && started is None); // checks retained_route_target_rule with runtime_selection_client::check_retained_route_target in runtime_selection::only_native_routing_leaves_a_generation_without_a_provider
}

pub fn check_migration_receipt(other: &str)
    requires other@ != "here"@,
{
    let absent = migration_receipt(None, "here");
    let recorded = migration_receipt(Some((Some(1), Some("here"))), "here");
    let foreign = migration_receipt(Some((Some(1), Some(other))), "here");
    let newer = migration_receipt(Some((Some(2), Some("here"))), "here");
    let bare = migration_receipt(Some((None, Some("here"))), "here");
    assert(absent is Absent && recorded is Recorded && foreign is Invalid && newer is Invalid && bare is Invalid); // checks migration_receipt_rule with runtime_selection_client::check_migration_receipt in runtime_selection::a_receipt_of_another_schema_or_deployment_is_an_error
}

pub fn check_routing_start() {
    let native = routing_start(true, false);
    let compatible = routing_start(false, false);
    let ready = routing_start(true, true);
    assert(native is Refuse && compatible is Backfill && ready is Ready); // checks routing_start_rule with runtime_selection_client::check_routing_start in runtime_selection::native_allocation_waits_for_the_migration_receipt
}

pub fn check_cutover_covered(id: &str, other: &str)
    requires id@ != other@,
{
    let routed = cutover_covered(Some(id), Some(id), None, 5);
    let foreign = cutover_covered(Some(id), Some(other), Some(5), 5);
    let missing = cutover_covered(Some(id), None, Some(5), 5);
    let retired = cutover_covered(None, None, Some(5), 5);
    let later = cutover_covered(None, None, Some(5), 6);
    let unread = cutover_covered(None, None, None, 0);
    assert(routed && !foreign && !missing && retired && !later && !unread); // checks cutover_covered_rule with runtime_selection_client::check_cutover_covered in runtime_selection::only_the_exact_route_or_the_exact_revision_covers_a_sandbox
}

pub fn check_retained_walk() {
    let first = retained_walk(true, false, false);
    let beside = retained_walk(true, false, true);
    let later = retained_walk(true, true, false);
    let compatible = retained_walk(false, false, false);
    assert(first.cutover && first.batch == 128 && !beside.cutover && beside.batch == 16 && !later.cutover && !compatible.cutover); // checks retained_walk_rule with runtime_selection_client::check_retained_walk in runtime_selection::only_the_first_native_start_is_the_cutover
}

pub fn check_fence_renewal_due() {
    let early = fence_renewal_due(true, 4);
    let due = fence_renewal_due(true, 5);
    let ordinary = fence_renewal_due(false, 60);
    assert(!early && due && !ordinary); // checks fence_renewal_due_rule with runtime_selection_client::check_fence_renewal_due in runtime_selection::only_the_first_native_start_is_the_cutover
}

pub fn check_route_wanted() {
    let compatible = route_wanted(false, true, false);
    let first = route_wanted(true, false, false);
    let running = route_wanted(true, true, true);
    let idle = route_wanted(true, true, false);
    assert(compatible && first && running && !idle); // checks route_wanted_rule with runtime_selection_client::check_route_wanted in runtime_selection::an_idle_sandbox_needs_no_route_after_the_native_start
}

pub fn check_batch_is_full() {
    let full = batch_is_full(16, 16);
    let last = batch_is_full(15, 16);
    let none = batch_is_full(0, 16);
    assert(full && !last && !none); // checks batch_is_full_rule with runtime_selection_client::check_batch_is_full in runtime_selection::an_idle_sandbox_needs_no_route_after_the_native_start
}

pub fn check_cutover_recorded() {
    let route = cutover_recorded(1, 0);
    let retired = cutover_recorded(0, 1);
    let none = cutover_recorded(0, 0);
    assert(route && retired && !none); // checks cutover_recorded_rule with runtime_selection_client::check_cutover_recorded in runtime_selection::only_the_exact_route_or_the_exact_revision_covers_a_sandbox
}

pub fn check_route_missing() {
    let missing = route_missing(true, false, false, false);
    let covered = route_missing(true, false, false, true);
    let running = route_missing(true, true, true, false);
    let idle = route_missing(true, true, false, false);
    assert(missing && !covered && running && !idle); // checks route_missing_rule with runtime_selection_client::check_route_missing in runtime_selection::an_idle_sandbox_needs_no_route_after_the_native_start
}

pub fn check_batch_pause() {
    let full = batch_pause(true, Some(5u64));
    let last = batch_pause(false, Some(5u64));
    let none = batch_pause(true, None::<u64>);
    assert(full == Some(5u64) && last is None && none is None); // checks batch_pause_rule with runtime_selection_client::check_batch_pause in runtime_selection::an_idle_sandbox_needs_no_route_after_the_native_start
}

}
