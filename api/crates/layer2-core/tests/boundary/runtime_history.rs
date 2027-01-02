use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use layer2_core::sandbox::runtime_history_rules::*;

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
