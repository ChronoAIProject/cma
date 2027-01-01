use cma_sandbox_domain::status::AgentStatus;
use cma_conversation_service::agent_log_fleet_policy::{
    fleet_log_enabled, fleet_log_enabled_rule, fleet_read_one_selection,
    fleet_bucket_selected, fleet_in_cooldown, fleet_insertion_evicts, fleet_preparation,
    fleet_percentage, fleet_snapshot, FleetPercentage, FleetPreparation, FleetPrepared, FleetSnapshot,
};
use vstd::prelude::*;

verus! {

pub fn check_fleet_bucket_selected() {
    let lower = fleet_bucket_selected(109, 10);
    let exact = fleet_bucket_selected(110, 10);
    let disabled = fleet_bucket_selected(100, 0);
    let full = fleet_bucket_selected(199, 100);
    assert(lower && !exact && !disabled && full); // checks fleet_bucket_selected_rule with check_fleet_bucket_selected in agent_log_fleet_policy::selected_bucket_is_strictly_below_the_enabled_percentage
}

pub fn check_fleet_in_cooldown() {
    let positive = fleet_in_cooldown(Some(1));
    let equality = fleet_in_cooldown(Some(0));
    let missing = fleet_in_cooldown(None);
    assert(positive && !equality && !missing); // checks fleet_in_cooldown_rule with check_fleet_in_cooldown in agent_log_fleet_policy::cooldown_expires_at_equality
}

pub fn check_fleet_insertion_evicts() {
    let new = fleet_insertion_evicts(false, 1024, 1024);
    let found = fleet_insertion_evicts(true, 1024, 1024);
    let room = fleet_insertion_evicts(false, 1023, 1024);
    assert(new && !found && !room); // checks fleet_insertion_evicts_rule with check_fleet_insertion_evicts in agent_log_fleet_policy::eviction_is_required_only_for_a_new_entry_at_capacity
}

pub fn check_fleet_preparation() {
    let audit = fleet_preparation::<(), ()>(Ok(Ok(FleetPrepared::Audited)));
    let reuse = fleet_preparation::<(), ()>(Ok(Ok(FleetPrepared::Reused)));
    let unavailable = fleet_preparation::<(), ()>(Ok(Err(())));
    let timeout = fleet_preparation::<(), ()>(Err(()));
    assert(audit == FleetPreparation::Success(FleetPrepared::Audited) && reuse == FleetPreparation::Success(FleetPrepared::Reused) && unavailable is Failed && timeout is Failed); // checks fleet_preparation_rule with check_fleet_preparation in agent_log_fleet_policy::preserves_success_kind_and_combines_failure_observations
}

pub fn check_fleet_snapshot() {
    let missing = fleet_snapshot(None);
    let deleted = fleet_snapshot(Some((AgentStatus::Deleted, true)));
    let known = fleet_snapshot(Some((AgentStatus::Stopped, true)));
    let repair = fleet_snapshot(Some((AgentStatus::Deleting, false)));
    assert(missing is Missing && deleted is Deleted && known is Trusted && repair is NeedsPreparation); // checks fleet_snapshot_rule with check_fleet_snapshot in agent_log_fleet_policy::prepares_only_a_present_untrusted_agent_that_is_not_deleted
}

pub fn check_fleet_percentage() {
    let disabled = fleet_percentage(0);
    let enabled = fleet_percentage(100);
    let invalid = fleet_percentage(101);
    assert(disabled == FleetPercentage::Disabled && enabled == FleetPercentage::Enabled && invalid == FleetPercentage::Invalid); // checks fleet_percentage_rule with check_fleet_percentage in agent_log_fleet_policy::rollout_configuration_has_exact_inclusive_bounds
}

pub fn check_fleet_log_enabled() {
    let skipped = || -> (answer: bool) requires false { false };
    let explicit = fleet_log_enabled(true, skipped);
    let selected = || -> (answer: bool) ensures answer { true };
    let selected = fleet_log_enabled(false, selected);
    let excluded = || -> (answer: bool) ensures !answer { false };
    let excluded = fleet_log_enabled(false, excluded);
    assert(explicit && selected && !excluded); // checks fleet_log_enabled_rule with check_fleet_log_enabled in agent_log_fleet_policy::explicit_agent_skips_fleet_selection
}

proof fn fleet_log_enabled_has_one_result<R: FnOnce() -> bool>(
    explicit: bool, select: R, first: bool, second: bool,
)
    requires
        fleet_read_one_selection(explicit, select),
        fleet_log_enabled_rule(explicit, select, first),
        fleet_log_enabled_rule(explicit, select, second),
    ensures first == second,
{
}
}
