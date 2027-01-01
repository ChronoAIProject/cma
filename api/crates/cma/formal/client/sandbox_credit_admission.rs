use cma::sandbox_credit_admission_rules::{
    access_revival_needs_credit, control_credit_target, fresh_credit_lookup, fresh_grant_policy,
    is_revive_control, launch_repair_needs_credit, retained_grant_needs_credit, rotation_needs_credit,
    maintenance_image_target, MaintenanceImage, RetainedGrantRequest,
};
use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::{SandboxOrigin, SandboxStatus};
use vstd::prelude::*;

verus! {

fn revive_before_snapshot(command: SandboxControl) {
    let refresh = is_revive_control(command);
    let pause = is_revive_control(SandboxControl::Pause);
    let revive = is_revive_control(SandboxControl::Revive);
    assert((refresh <==> command == SandboxControl::Revive) && !pause && revive); // checks revive_control_rule with revive_before_snapshot in revive_reservation_credit_rules
}

fn revive_from_paused_or_pausing(command: SandboxControl, status: SandboxStatus) {
    let refresh = control_credit_target(command, status);
    let pausing = control_credit_target(SandboxControl::Revive, SandboxStatus::Pausing);
    let active = control_credit_target(SandboxControl::Revive, SandboxStatus::Active);
    assert((refresh <==> command == SandboxControl::Revive && (status == SandboxStatus::Paused || status == SandboxStatus::Pausing)) && pausing && !active); // checks control_credit_target_rule with revive_from_paused_or_pausing in revive_reservation_credit_rules
}

fn only_successful_empty_lookups<T, E>(row: T, error: E) {
    let absent = fresh_credit_lookup(&Ok::<Option<T>, E>(None));
    let replay = fresh_credit_lookup(&Ok::<Option<T>, E>(Some(row)));
    let failed = fresh_credit_lookup(&Err::<Option<T>, E>(error));
    assert(absent && !replay && !failed); // checks fresh_credit_lookup_rule with only_successful_empty_lookups in credit_refresh_requires_successful_empty_lookup
}

fn only_unrecorded_access_revival(phase: AgentAccessPhase, operation: Option<&str>) {
    let refresh = access_revival_needs_credit(phase, operation);
    let fresh = access_revival_needs_credit(AgentAccessPhase::Reviving, None);
    let replay = access_revival_needs_credit(AgentAccessPhase::Reviving, Some("revive-op"));
    let waiting = access_revival_needs_credit(AgentAccessPhase::WaitingQuiet, None);
    assert((refresh <==> phase == AgentAccessPhase::Reviving && operation.is_none()) && fresh && !replay && !waiting); // checks access_revival_credit_rule with only_unrecorded_access_revival in consented_revival_credit_rules
}

fn grant_requires_fresh_policy<T>(current: &T) {
    let absent = fresh_grant_policy::<T>(None);
    let present = fresh_grant_policy(Some(current));
    assert(!absent && present); // checks fresh_grant_policy_rule with grant_requires_fresh_policy in retained_grant_credit_rules
}

fn grant_requires_exact_request_and_no_terminal_record(request: RetainedGrantRequest) {
    let changed_generation = if request.predecessor_generation == 0 { 1 } else { 0 };
    assert(changed_generation != request.predecessor_generation);
    let changed = RetainedGrantRequest { predecessor_generation: changed_generation, ..request };
    assert(changed.predecessor_generation != request.predecessor_generation);
    let exact = retained_grant_needs_credit(request, request, false, false);
    let predecessor_changed = retained_grant_needs_credit(changed, request, false, false);
    let replay = retained_grant_needs_credit(request, request, true, false);
    let aborted = retained_grant_needs_credit(request, request, false, true);
    assert(exact && !predecessor_changed && !replay && !aborted); // checks retained_grant_credit_rule with grant_requires_exact_request_and_no_terminal_record in retained_grant_credit_rules
}

fn only_image_requests_supply_a_target(image: &str) {
    let user = maintenance_image_target(MaintenanceImage::Rotation(image));
    let fleet = maintenance_image_target(MaintenanceImage::FleetRotation(image));
    let custom = maintenance_image_target(MaintenanceImage::Custom(image));
    let inactivity = maintenance_image_target(MaintenanceImage::Inactivity);
    let retained = maintenance_image_target(MaintenanceImage::RetainedTransition);
    let abort = maintenance_image_target(MaintenanceImage::RetainedTransitionAbort);
    assert(user == Some(image) && fleet == Some(image) && custom == Some(image) && inactivity.is_none() && retained.is_none() && abort.is_none()); // checks maintenance_image_rule with only_image_requests_supply_a_target in rotation_credit_rules
}

fn rotation_requires_target_and_live_parent(status: SandboxStatus, target: Option<&str>) {
    let refresh = rotation_needs_credit(target, status);
    let paused = rotation_needs_credit(Some("target"), SandboxStatus::Paused);
    let no_target = rotation_needs_credit(None, SandboxStatus::Active);
    let reviving = rotation_needs_credit(Some("target"), SandboxStatus::Reviving);
    assert((refresh <==> target.is_some() && (status == SandboxStatus::Active || status == SandboxStatus::Paused)) && paused && !no_target && !reviving); // checks rotation_credit_rule with rotation_requires_target_and_live_parent in rotation_credit_rules
}

fn repair_requires_exact_predecessor(owner: &str, different_owner: &str, origin: &SandboxOrigin,
    trigger: &SandboxOrigin, other_trigger: &SandboxOrigin, lifecycle: &SandboxOrigin)
    requires owner@ != different_owner@,
        match (trigger, other_trigger, lifecycle) {
            (SandboxOrigin::Trigger { launch_id: own }, SandboxOrigin::Trigger { launch_id: foreign },
                SandboxOrigin::Lifecycle { operation_id: other_kind }) =>
                own@ != foreign@ && own@ == other_kind@,
            _ => false,
        },
{
    let exact = launch_repair_needs_credit(owner, owner, origin, origin, 9, 9, true);
    let foreign_owner = launch_repair_needs_credit(owner, different_owner, origin, origin, 9, 9, true);
    let stale = launch_repair_needs_credit(owner, owner, origin, origin, 9, 8, true);
    let ineligible = launch_repair_needs_credit(owner, owner, origin, origin, 9, 9, false);
    let foreign_origin = launch_repair_needs_credit(owner, owner, trigger, other_trigger, 9, 9, true);
    let foreign_kind = launch_repair_needs_credit(owner, owner, trigger, lifecycle, 9, 9, true);
    assert(exact && !foreign_owner && !stale && !ineligible && !foreign_origin && !foreign_kind); // checks launch_repair_credit_rule with repair_requires_exact_predecessor in launch_repair_credit_rules
}

}
