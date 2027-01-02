use cma_operation_runner::fenced_timeout::create_workspace_terminal_frame::*;
use cma_sandbox_domain::{status::WorkspaceStatus as W, SandboxModelError};

#[test]
fn workspace_transition_keeps_exact_fields_and_refusal_priority() {
    let ready = workspace_transition_frame::<u64, u64>(
        W::Preparing,
        W::Ready,
        7,
        true,
        None,
        51,
        Some(19),
        Some(23),
    )
    .unwrap();
    assert_eq!(
        (
            ready.status,
            ready.failure,
            ready.revision,
            ready.ready_at,
            ready.removed_at
        ),
        (W::Ready, None, 8, Some(51), Some(23))
    );
    let removed = workspace_transition_frame::<u64, u64>(
        W::Removing,
        W::Removed,
        8,
        false,
        None,
        52,
        Some(19),
        Some(23),
    )
    .unwrap();
    assert_eq!(
        (
            removed.status,
            removed.failure,
            removed.revision,
            removed.ready_at,
            removed.removed_at
        ),
        (W::Removed, None, 9, Some(19), Some(52))
    );
    let failed = workspace_transition_frame(
        W::Preparing,
        W::Failed,
        9,
        false,
        Some(31),
        53,
        Some(19),
        Some(23),
    )
    .unwrap();
    assert_eq!(
        (
            failed.status,
            failed.failure,
            failed.revision,
            failed.ready_at,
            failed.removed_at
        ),
        (W::Failed, Some(31), 10, Some(19), Some(23))
    );
    assert!(matches!(
        workspace_transition_frame(
            W::Removed,
            W::Ready,
            u64::MAX,
            false,
            Some(31),
            55,
            None,
            None
        ),
        Err(SandboxModelError::InvalidValue {
            field: "workspace.failed"
        })
    ));
    assert!(matches!(
        workspace_transition_frame::<u64, u64>(
            W::Removed,
            W::Ready,
            u64::MAX,
            false,
            None,
            55,
            None,
            None
        ),
        Err(SandboxModelError::InvalidTransition {
            resource: "workspace",
            from: "removed",
            to: "ready"
        })
    ));
    assert!(matches!(
        workspace_transition_frame::<u64, u64>(
            W::Preparing,
            W::Ready,
            u64::MAX,
            false,
            None,
            55,
            None,
            None
        ),
        Err(SandboxModelError::InvalidValue {
            field: "workspace.resolved_commit"
        })
    ));
    assert!(matches!(
        workspace_transition_frame::<u64, u64>(
            W::Preparing,
            W::Ready,
            u64::MAX,
            true,
            None,
            55,
            None,
            None
        ),
        Err(SandboxModelError::InvalidValue {
            field: "workspace.revision"
        })
    ));
}

#[test]
fn recovery_settlement_keeps_exact_last_attempt_and_source() {
    assert!(workspace_recovery_settlement::<u64, u64>(
        None,
        "effect",
        None,
        WorkspaceRecoverySource::Snapshot(Some(7))
    )
    .is_none());
    assert!(workspace_recovery_settlement::<u64, u64>(
        Some("foreign"),
        "effect",
        None,
        WorkspaceRecoverySource::Snapshot(Some(7))
    )
    .is_none());
    let success = workspace_recovery_settlement::<u64, u64>(
        Some("effect"),
        "effect",
        None,
        WorkspaceRecoverySource::Snapshot(Some(7)),
    )
    .unwrap();
    assert!(success.failure.is_none());
    assert!(matches!(
        success.source_commit,
        WorkspaceRecoverySourceWrite::Replace(Some(7))
    ));
    let missing = workspace_recovery_settlement::<u64, u64>(
        Some("effect"),
        "effect",
        None,
        WorkspaceRecoverySource::Snapshot(None),
    )
    .unwrap();
    assert!(matches!(
        missing.source_commit,
        WorkspaceRecoverySourceWrite::Replace(None)
    ));
    let other = workspace_recovery_settlement::<u64, u64>(
        Some("effect"),
        "effect",
        None,
        WorkspaceRecoverySource::Other,
    )
    .unwrap();
    assert!(matches!(
        other.source_commit,
        WorkspaceRecoverySourceWrite::Keep
    ));
    let failure = workspace_recovery_settlement::<u64, u64>(
        Some("effect"),
        "effect",
        Some(19),
        WorkspaceRecoverySource::Snapshot(Some(7)),
    )
    .unwrap();
    assert_eq!(failure.failure, Some(19));
    assert!(matches!(
        failure.source_commit,
        WorkspaceRecoverySourceWrite::Keep
    ));
}

#[test]
fn workspace_recovery_retains_the_exact_profile_name_error() {
    assert_eq!(
        workspace_recovery_name(Ok("project".to_owned()), "project", "conflict"),
        Ok(())
    );
    assert_eq!(
        workspace_recovery_name(Ok("foreign".to_owned()), "project", "conflict"),
        Err("conflict")
    );
    assert_eq!(
        workspace_recovery_name(Err("profile decoding failed"), "project", "conflict"),
        Err("profile decoding failed")
    );
}
