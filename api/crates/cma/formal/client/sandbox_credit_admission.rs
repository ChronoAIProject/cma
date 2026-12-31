use cma::sandbox_credit_admission_rules::{
    access_revival_needs_credit, control_credit_target, fresh_credit_lookup, is_revive_control,
    maintenance_image_target, rotation_needs_credit, MaintenanceImage,
};
use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::SandboxStatus;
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


}
