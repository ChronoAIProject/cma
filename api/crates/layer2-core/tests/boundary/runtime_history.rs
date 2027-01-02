use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use layer2_core::sandbox::runtime_history_rules::*;
use layer2_core::sandbox::SandboxRuntimeImageOrigin;

#[test]
fn interruption_uses_the_exact_parsed_time_and_memory_limit() {
    assert!(interruption_record_valid(Some(0), 1));
    assert!(!interruption_record_valid(None, 1));
    assert!(!interruption_record_valid(Some(0), 0));
}

#[test]
fn provider_version_does_not_trim_or_accept_control_characters() {
    assert!(retained_resource_version_valid(" "));
    assert!(retained_resource_version_valid(&"é".repeat(256)));
    assert!(!retained_resource_version_valid(&"é".repeat(257)));
    assert!(!retained_resource_version_valid(""));
    assert!(!retained_resource_version_valid("version\u{85}"));
}

#[test]
fn either_terminal_stamp_settles_a_runtime_update() {
    assert!(!runtime_update_terminal(None, None));
    assert!(runtime_update_terminal(Some("complete"), None));
    assert!(runtime_update_terminal(None, Some("failed")));
}

#[test]
fn legacy_rollback_requires_every_retained_condition() {
    let original = LegacySettledUpdate {
        rollback_settled: true,
        status: SandboxStatus::Paused,
        has_operation: false,
        started: true,
        has_failure: true,
        has_retained_transition: false,
    };
    assert!(legacy_settled_update(original));
    for changed in [
        LegacySettledUpdate {
            rollback_settled: false,
            ..original
        },
        LegacySettledUpdate {
            status: SandboxStatus::Rotating,
            ..original
        },
        LegacySettledUpdate {
            has_operation: true,
            ..original
        },
        LegacySettledUpdate {
            started: false,
            ..original
        },
        LegacySettledUpdate {
            has_failure: false,
            ..original
        },
        LegacySettledUpdate {
            has_retained_transition: true,
            ..original
        },
    ] {
        assert!(!legacy_settled_update(changed));
    }
}

#[test]
fn failed_allocation_needs_the_original_revive_fence() {
    assert!(failed_revive_candidate(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
        1,
    ));
    for (kind, phase, fence) in [
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 0),
        (MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 1),
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 1),
    ] {
        assert!(!failed_revive_candidate(kind, phase, fence));
    }
}

#[test]
fn failed_allocation_deadline_keeps_exact_signed_milliseconds() {
    assert!(failed_revive_deadline_matches(Some(12), 27, 12_027));
    assert!(!failed_revive_deadline_matches(Some(12), 27, 12_028));
    assert!(!failed_revive_deadline_matches(None, 27, 12_027));
    assert!(!failed_revive_deadline_matches(Some(u64::MAX), 27, 12_027));
    assert!(failed_revive_deadline_matches(
        Some(0),
        i64::MAX as u128,
        i64::MAX,
    ));
    assert!(!failed_revive_deadline_matches(
        Some(1),
        i64::MAX as u128,
        i64::MAX,
    ));
}

#[test]
fn recorded_image_origin_preserves_explicit_authority_and_first_refusal() {
    use SandboxRuntimeImageOrigin::{ManagedDesktop, ManagedMachine, UserSelected};
    assert!(explicitly_managed_image(Some(ManagedDesktop)));
    assert!(explicitly_managed_image(Some(ManagedMachine)));
    assert!(!explicitly_managed_image(Some(UserSelected)));
    assert!(!explicitly_managed_image(None));

    let trigger = RecordedImageOrigin {
        trigger: true,
        lifecycle: false,
        explicit: Some(ManagedMachine),
        profile_image: None,
        machine_image: Some("original-machine"),
        has_custom_runtime: false,
    };
    assert_eq!(
        recorded_trigger_machine_image(trigger),
        Some("original-machine")
    );
    assert!(validate_recorded_image_origin(trigger).is_ok());
    let bad_trigger = RecordedImageOrigin {
        profile_image: Some("explicit-profile"),
        ..trigger
    };
    assert!(recorded_trigger_machine_image(bad_trigger).is_none());
    assert!(matches!(
        validate_recorded_image_origin(bad_trigger),
        Err(ImageOriginRefusal::TriggerMachineImage)
    ));
    assert!(matches!(
        validate_recorded_image_origin(RecordedImageOrigin {
            machine_image: None,
            ..bad_trigger
        }),
        Err(ImageOriginRefusal::RuntimeImageOrigin)
    ));
    assert!(validate_recorded_image_origin(RecordedImageOrigin {
        trigger: false,
        lifecycle: true,
        machine_image: None,
        explicit: Some(UserSelected),
        has_custom_runtime: true,
        ..bad_trigger
    })
    .is_ok());
}

#[test]
fn update_history_preserves_clock_version_and_terminal_shape() {
    assert_eq!(runtime_update_header(Some(0), "original"), Some("original"));
    assert_eq!(runtime_update_header(None, "original"), None);
    assert!(runtime_update_version_valid(" version "));
    assert!(runtime_update_version_valid(&"é".repeat(256)));
    assert!(!runtime_update_version_valid(&"é".repeat(257)));
    assert!(!runtime_update_version_valid(" \u{a0}"));
    assert!(!runtime_update_version_valid("pin\u{85}"));
    assert!(optional_update_time_valid(None));
    assert!(optional_update_time_valid(Some(Some(0))));
    assert!(!optional_update_time_valid(Some(None)));
    for (start, completed, failed, payload, expected) in [
        (false, false, false, true, true),
        (true, true, false, false, true),
        (true, true, false, true, false),
        (false, true, false, false, false),
        (true, false, true, true, true),
        (true, false, true, false, false),
        (true, true, true, true, false),
    ] {
        assert_eq!(
            runtime_update_end_valid(start, completed, failed, payload),
            expected
        );
    }
}

#[test]
fn suspended_runtime_preserves_exact_generation_home_and_status() {
    assert!(suspended_runtime_generation(Some(4), 4));
    assert!(!suspended_runtime_generation(Some(5), 4));
    assert!(!suspended_runtime_generation(Some(0), 4));
    assert!(!suspended_runtime_generation(None, 4));
    assert!(suspended_runtime_status(SandboxStatus::Paused));
    assert!(suspended_runtime_status(SandboxStatus::Retiring));
    assert!(!suspended_runtime_status(SandboxStatus::Active));
    assert!(!suspended_runtime_status(SandboxStatus::Retired));
    assert_eq!(
        suspended_runtime_choice(Some("retained"), false),
        Ok(Some("retained"))
    );
    assert_eq!(suspended_runtime_choice(Some("retained"), true), Err(()));
    assert_eq!(suspended_runtime_choice(None::<u64>, true), Ok(None));
    assert!(suspended_runtime_home(Some((false, true))));
    assert!(!suspended_runtime_home(Some((true, true))));
    assert!(!suspended_runtime_home(Some((false, false))));
    assert!(!suspended_runtime_home(None));
}

#[test]
fn only_an_unsettled_request_is_read_as_open() {
    assert!(runtime_update_settled(None));
    assert!(runtime_update_settled(Some((true, false))));
    assert!(runtime_update_settled(Some((false, true))));
    assert!(!runtime_update_settled(Some((false, false))));
    assert_eq!(
        open_runtime_update(false, || Some("original")),
        Some("original")
    );
    assert_eq!(
        open_runtime_update(true, || -> Option<u64> {
            panic!("settled request was read")
        }),
        None,
    );
}

#[test]
fn retained_transition_checks_original_custody_before_the_suspended_source() {
    let header = RetainedTransitionHeader {
        sandbox: "sandbox",
        original_sandbox: "sandbox",
        owner: "owner",
        original_owner: "owner",
        expected_revision: 7,
        revision: 8,
        automatic: false,
        started: true,
        update_target: "target",
        request_target: "target",
        successor: 3,
        predecessor: 2,
        high_water: 3,
    };
    assert!(retained_transition_header(header));
    assert!(!retained_transition_header(RetainedTransitionHeader {
        expected_revision: 8,
        ..header
    }));
    assert!(!retained_transition_header(RetainedTransitionHeader {
        automatic: true,
        ..header
    }));
    assert!(retained_transition_recheck(SandboxStatus::Reviving, false));
    assert!(!retained_transition_recheck(SandboxStatus::Reviving, true));
    assert!(!retained_transition_recheck(SandboxStatus::Rotating, false));
    let held = RetainedTransitionLease {
        operation: "operation",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
    };
    let inspect = |lease, target, successor, suspended| {
        retained_transition_custody(
            lease,
            "operation",
            target,
            "target",
            successor,
            3,
            suspended,
        )
    };
    assert!(matches!(
        inspect(Some(held), Some("target"), 3, true),
        RetainedTransitionCustody::CheckSuspended
    ));
    assert!(matches!(
        inspect(Some(held), Some("target"), 3, false),
        RetainedTransitionCustody::Complete
    ));
    assert!(matches!(
        inspect(
            Some(RetainedTransitionLease {
                phase: OpExecPhase::FencingRollback,
                ..held
            }),
            Some("target"),
            3,
            true
        ),
        RetainedTransitionCustody::Complete
    ));
    assert!(matches!(
        inspect(Some(held), Some("foreign"), 3, true),
        RetainedTransitionCustody::Refuse
    ));
    assert!(matches!(
        inspect(Some(held), Some("target"), 2, true),
        RetainedTransitionCustody::Refuse
    ));
    assert!(matches!(
        inspect(None, Some("target"), 3, true),
        RetainedTransitionCustody::Refuse
    ));
}

#[test]
fn retained_source_preserves_original_predecessor_and_a_real_change() {
    assert!(retained_source_identity(1, true, Some("uid"), "uid"));
    assert!(!retained_source_identity(0, true, Some("uid"), "uid"));
    assert!(!retained_source_identity(1, false, Some("uid"), "uid"));
    assert!(!retained_source_identity(1, true, Some("another"), "uid"));
    assert!(retained_source_binding(
        "home",
        "home",
        Some(3),
        3,
        "old",
        "old"
    ));
    assert!(!retained_source_binding(
        "other",
        "home",
        Some(3),
        3,
        "old",
        "old"
    ));
    assert!(!retained_source_binding(
        "home", "home", None, 3, "old", "old"
    ));
    assert!(!retained_source_binding(
        "home",
        "home",
        Some(3),
        3,
        "new",
        "old"
    ));
    assert!(retained_source_change("old", "new", false, false));
    assert!(retained_source_change("old", "old", false, true));
    assert!(!retained_source_change("old", "old", false, false));
}

#[test]
fn failed_provision_rejects_competing_authority_and_wrong_generation() {
    let record = FailedProvisionRecord {
        status: SandboxStatus::Failed,
        owner: "owner",
        original_owner: "owner",
        failure_class: Some("provisioning_failed"),
        has_runtime: false,
        has_work_lease: false,
        has_provision: false,
        has_home_recovery: false,
        same_source: true,
        home_unreleased: Some(true),
        has_unpublished_recovery: false,
        attempted_unpublished_recovery: false,
    };
    assert!(failed_provision_record(record));
    assert!(!failed_provision_record(FailedProvisionRecord {
        failure_class: None,
        ..record
    }));
    assert!(!failed_provision_record(FailedProvisionRecord {
        owner: "foreign",
        ..record
    }));
    assert!(!failed_provision_record(FailedProvisionRecord {
        same_source: false,
        ..record
    }));
    assert!(!failed_provision_record(FailedProvisionRecord {
        has_unpublished_recovery: true,
        ..record
    }));
    assert!(!failed_provision_record(FailedProvisionRecord {
        home_unreleased: Some(false),
        ..record
    }));
    assert!(failed_provision_generations(3, 3, Some(2), 2));
    assert!(!failed_provision_generations(3, 4, Some(2), 2));
    assert!(!failed_provision_generations(3, 3, Some(1), 2));
    assert!(!failed_provision_generations(3, 3, Some(3), 3));
}
