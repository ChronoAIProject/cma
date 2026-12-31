//! Literal cases for the rules shared with the Agent Manager store.

use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::SandboxStatus;

#[path = "../src/store/sandbox_credit_admission_rules.rs"]
mod rules;

use rules::*;

#[test]
fn revive_reservation_credit_rules() {
    assert!(!is_revive_control(SandboxControl::Pause));
    assert!(!is_revive_control(SandboxControl::Retire));
    assert!(is_revive_control(SandboxControl::Revive));
    for status in [SandboxStatus::Pausing, SandboxStatus::Paused] {
        assert!(control_credit_target(SandboxControl::Revive, status));
        assert!(!control_credit_target(SandboxControl::Pause, status));
    }
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        assert!(!control_credit_target(SandboxControl::Revive, status));
    }
}

#[test]
fn credit_refresh_requires_successful_empty_lookup() {
    for (lookup, refresh) in [
        (Ok(None), true),
        (Ok(Some("recorded")), false),
        (Err("unauthorized"), false),
        (Err("unavailable"), false),
    ] {
        assert_eq!(fresh_credit_lookup(&lookup), refresh);
    }
}

#[test]
fn consented_revival_credit_rules() {
    assert!(access_revival_needs_credit(
        AgentAccessPhase::Reviving,
        None
    ));
    assert!(!access_revival_needs_credit(
        AgentAccessPhase::Reviving,
        Some("already-recorded")
    ));
    assert!(!access_revival_needs_credit(
        AgentAccessPhase::Granting,
        None
    ));
}

#[test]
fn rotation_credit_rules() {
    for request in [
        MaintenanceImage::Rotation("image"),
        MaintenanceImage::FleetRotation("image"),
        MaintenanceImage::Custom("image"),
    ] {
        assert_eq!(maintenance_image_target(request), Some("image"));
    }
    for request in [
        MaintenanceImage::Inactivity,
        MaintenanceImage::RetainedTransition,
        MaintenanceImage::RetainedTransitionAbort,
    ] {
        assert_eq!(maintenance_image_target(request), None);
    }
    assert!(rotation_needs_credit(Some("image"), SandboxStatus::Active));
    assert!(rotation_needs_credit(Some("image"), SandboxStatus::Paused));
    assert!(!rotation_needs_credit(None, SandboxStatus::Active));
    assert!(!rotation_needs_credit(
        Some("image"),
        SandboxStatus::Pausing
    ));
    assert!(!rotation_needs_credit(
        Some("image"),
        SandboxStatus::Reviving
    ));
}
