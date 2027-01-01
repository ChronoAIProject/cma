//! Literal cases for the rules shared with the Agent Manager store.

use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::{SandboxOrigin, SandboxStatus};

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
fn retained_grant_credit_rules() {
    assert!(!fresh_grant_policy::<&str>(None));
    assert!(fresh_grant_policy(Some(&"policy")));

    let exact = RetainedGrantRequest {
        sandbox: "sandbox",
        owner: "owner",
        expected_revision: 4,
        grant: "grant",
        policy_revision: 5,
        predecessor_uid: "uid",
        predecessor_version: "3",
        predecessor_request: "request",
        predecessor_home: "home",
        predecessor_image: "old-image",
        predecessor_generation: 2,
        predecessor_journal: false,
        target_image: "new-image",
        target_config: "config",
        journal_recovery: true,
    };
    assert!(retained_grant_needs_credit(exact, exact, false, false));
    assert!(!retained_grant_needs_credit(exact, exact, true, false));
    assert!(!retained_grant_needs_credit(exact, exact, false, true));

    let changed_requests = [
        RetainedGrantRequest {
            sandbox: "different",
            ..exact
        },
        RetainedGrantRequest {
            owner: "different",
            ..exact
        },
        RetainedGrantRequest {
            expected_revision: 6,
            ..exact
        },
        RetainedGrantRequest {
            grant: "different",
            ..exact
        },
        RetainedGrantRequest {
            policy_revision: 6,
            ..exact
        },
        RetainedGrantRequest {
            predecessor_uid: "different",
            ..exact
        },
        RetainedGrantRequest {
            predecessor_version: "4",
            ..exact
        },
        RetainedGrantRequest {
            predecessor_request: "different",
            ..exact
        },
        RetainedGrantRequest {
            predecessor_home: "different",
            ..exact
        },
        RetainedGrantRequest {
            predecessor_image: "different",
            ..exact
        },
        RetainedGrantRequest {
            predecessor_generation: 3,
            ..exact
        },
        RetainedGrantRequest {
            predecessor_journal: true,
            ..exact
        },
        RetainedGrantRequest {
            target_image: "different",
            ..exact
        },
        RetainedGrantRequest {
            target_config: "different",
            ..exact
        },
        RetainedGrantRequest {
            journal_recovery: false,
            ..exact
        },
    ];
    for requested in changed_requests {
        assert!(!retained_grant_needs_credit(exact, requested, false, false));
    }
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

#[test]
fn launch_repair_credit_rules() {
    let trigger = SandboxOrigin::Trigger {
        launch_id: "launch".into(),
    };
    let other_trigger = SandboxOrigin::Trigger {
        launch_id: "other-launch".into(),
    };
    let lifecycle = SandboxOrigin::Lifecycle {
        operation_id: "launch".into(),
    };
    for origin in [&trigger, &lifecycle, &SandboxOrigin::Manual] {
        assert!(launch_repair_needs_credit(
            "owner", "owner", origin, origin, 9, 9, true
        ));
    }
    for (owner, origin, revision, repairable) in [
        ("foreign", &trigger, 9, true),
        ("owner", &other_trigger, 9, true),
        ("owner", &lifecycle, 9, true),
        ("owner", &SandboxOrigin::Manual, 9, true),
        ("owner", &trigger, 8, true),
        ("owner", &trigger, 9, false),
    ] {
        assert!(!launch_repair_needs_credit(
            "owner", owner, &trigger, origin, 9, revision, repairable
        ));
    }
}
