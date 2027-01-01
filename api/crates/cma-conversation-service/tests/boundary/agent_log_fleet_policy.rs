use cma_sandbox_domain::status::AgentStatus;
use cma_conversation_service::agent_log_fleet_policy::{
    fleet_log_enabled,
    fleet_bucket_selected, fleet_in_cooldown, fleet_insertion_evicts, fleet_preparation,
    fleet_percentage, fleet_snapshot, FleetPercentage, FleetPreparation, FleetPrepared, FleetSnapshot,
};

#[test]
fn selected_bucket_is_strictly_below_the_enabled_percentage() {
    assert!(fleet_bucket_selected(109, 10));
    assert!(!fleet_bucket_selected(110, 10));
    assert!(!fleet_bucket_selected(100, 0));
    assert!(fleet_bucket_selected(199, 100));
}

#[test]
fn cooldown_expires_at_equality() {
    assert!(fleet_in_cooldown(Some(1)));
    assert!(!fleet_in_cooldown(Some(0)));
    assert!(!fleet_in_cooldown(None));
}

#[test]
fn eviction_is_required_only_for_a_new_entry_at_capacity() {
    assert!(fleet_insertion_evicts(false, 1024, 1024));
    assert!(!fleet_insertion_evicts(true, 1024, 1024));
    assert!(!fleet_insertion_evicts(false, 1023, 1024));
}

#[test]
fn preserves_success_kind_and_combines_failure_observations() {
    assert_eq!(fleet_preparation::<(), ()>(Ok(Ok(FleetPrepared::Audited))), FleetPreparation::Success(FleetPrepared::Audited));
    assert_eq!(fleet_preparation::<(), ()>(Ok(Ok(FleetPrepared::Reused))), FleetPreparation::Success(FleetPrepared::Reused));
    assert_eq!(fleet_preparation::<(), ()>(Ok(Err(()))), FleetPreparation::Failed);
    assert_eq!(fleet_preparation::<(), ()>(Err(())), FleetPreparation::Failed);
}

#[test]
fn prepares_only_a_present_untrusted_agent_that_is_not_deleted() {
    assert_eq!(fleet_snapshot(None), FleetSnapshot::Missing);
    assert_eq!(fleet_snapshot(Some((AgentStatus::Deleted, true))), FleetSnapshot::Deleted);
    assert_eq!(fleet_snapshot(Some((AgentStatus::Stopped, true))), FleetSnapshot::Trusted);
    assert_eq!(fleet_snapshot(Some((AgentStatus::Deleting, false))), FleetSnapshot::NeedsPreparation);
}

#[test]
fn rollout_configuration_has_exact_inclusive_bounds() {
    assert_eq!(fleet_percentage(0), FleetPercentage::Disabled);
    assert_eq!(fleet_percentage(1), FleetPercentage::Enabled);
    assert_eq!(fleet_percentage(100), FleetPercentage::Enabled);
    assert_eq!(fleet_percentage(101), FleetPercentage::Invalid);
}

#[test]
fn explicit_agent_skips_fleet_selection() {
    assert!(fleet_log_enabled(true, || panic!("explicit Agent skips the fleet selector")));
    assert!(fleet_log_enabled(false, || true));
    assert!(!fleet_log_enabled(false, || false));
}
