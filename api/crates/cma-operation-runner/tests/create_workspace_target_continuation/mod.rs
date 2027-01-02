use cma_operation_runner::{
    fenced_timeout::create_workspace_target_continuation::*, workspace::runtime::RuntimeReply,
};
use cma_runtime_wire::wire::v4::InitializeWorkspaceFailureEvidence;

#[test]
fn inspection_retains_failure_and_conclusive_retirement() {
    assert!(matches!(
        workspace_initialization_inspection::<u64, u64, u64>(
            WorkspaceInitializationInspection::Found {
                parent: 7,
                runtime: 9
            }
        ),
        WorkspaceInitializationInspectionAction::Request {
            parent: 7,
            runtime: 9
        }
    ));
    for (class, retryable, expected) in [
        ("workspace_parent_retired", false, false),
        ("workspace_parent_retired", true, true),
        ("other", false, true),
    ] {
        assert!(
            matches!(workspace_initialization_inspection::<u64,u64,u64>(WorkspaceInitializationInspection::Failed {failure:31,class,retryable}),WorkspaceInitializationInspectionAction::Refused {failure:31,retryable} if retryable==expected)
        );
    }
}

#[test]
fn request_then_owner_selects_exact_target_or_error() {
    assert!(matches!(
        workspace_initialization_target::<u64, u64, u64, u64, u64>(
            WorkspaceInitializationTargetObservation::Request {
                parent: 7,
                runtime: 9,
                observed: Ok(11)
            }
        ),
        WorkspaceInitializationTargetAction::ConfirmOwner {
            parent: 7,
            runtime: 9,
            request: 11
        }
    ));
    assert!(matches!(
        workspace_initialization_target::<u64, u64, u64, u64, u64>(
            WorkspaceInitializationTargetObservation::Request {
                parent: 7,
                runtime: 9,
                observed: Err(31)
            }
        ),
        WorkspaceInitializationTargetAction::RequestRefused(31)
    ));
    assert!(matches!(
        workspace_initialization_target::<u64, u64, u64, u64, u64>(
            WorkspaceInitializationTargetObservation::Owner {
                parent: 7,
                runtime: 9,
                request: 11,
                owner: None
            }
        ),
        WorkspaceInitializationTargetAction::OwnerMissing
    ));
    assert!(matches!(
        workspace_initialization_target::<u64, u64, u64, u64, u64>(
            WorkspaceInitializationTargetObservation::Owner {
                parent: 7,
                runtime: 9,
                request: 11,
                owner: Some(13)
            }
        ),
        WorkspaceInitializationTargetAction::Pin {
            parent: 7,
            runtime: 9,
            request: 11,
            owner: 13
        }
    ));
}

#[test]
fn reply_retains_exact_discard_and_separate_stale() {
    let proof = InitializeWorkspaceFailureEvidence {
        rt_op_id: "operation".into(),
        workspace_id: "workspace".into(),
        name: "project".into(),
        authority_fence: 7,
        reason: "original".into(),
    };
    assert!(
        matches!(workspace_initialization_reply(WorkspaceInitializationAdapterReply::Discard(&proof)),RuntimeReply::Discard(actual) if actual == &proof)
    );
    assert!(matches!(
        workspace_initialization_reply(WorkspaceInitializationAdapterReply::Stale),
        RuntimeReply::Stale
    ));
    assert!(matches!(
        workspace_initialization_reply(WorkspaceInitializationAdapterReply::Unavailable),
        RuntimeReply::Unavailable
    ));
}

#[test]
fn actual_discard_publishes_and_other_error_retries() {
    assert!(matches!(
        workspace_initialization_discard::<u64, u64>(31, Some(17)),
        WorkspaceInitializationDiscard::Publish(17)
    ));
    assert!(matches!(
        workspace_initialization_discard::<u64, u64>(31, None),
        WorkspaceInitializationDiscard::Retry(31)
    ));
}

#[test]
fn actual_initialization_failure_tags_preserve_exact_discard() {
    use WorkspaceInitializationFailure::*;
    let proof = InitializeWorkspaceFailureEvidence {
        rt_op_id: "fixture".into(),
        workspace_id: "workspace".into(),
        name: "project".into(),
        authority_fence: 7,
        reason: "fixture discard".into(),
    };
    assert!(matches!(
        workspace_initialization_failure(StaleFence),
        RuntimeReply::Stale
    ));
    assert!(
        matches!(workspace_initialization_failure(InitializeWorkspaceDiscarded(&proof)), RuntimeReply::Discard(actual) if std::ptr::eq(actual, &proof))
    );
    for error in [
        PromptNotWritten,
        InputAuthorityUnavailable,
        Unavailable,
        DesktopStarting,
        DesktopFailed,
        NativeClaimNotReady,
        Rejected,
        AdmittedSandboxSpecDrift,
        NativePoolConfigurationDrift,
        NativePoolBindingUidMismatch,
        NativePoolTargetWatermarkDrift,
        NativePoolTargetSuperseded,
        NativePoolDrainUnrecordedClaim,
        NativePoolDrainAttachedMember,
        NativePoolDefinitionAbsent,
        AccessRevoked,
        SkillUpgradeRefused,
        OperationIdentityConflict,
        RuntimeLedgerHold,
        RuntimeStartupHold,
        AtCapacity,
        TransactionCleanupCapacityExhausted,
        RuntimeCapacity,
        Unsupported,
        RuntimeContractMismatch,
        RuntimeTargetStartupExited,
    ] {
        assert!(matches!(
            workspace_initialization_failure(error),
            RuntimeReply::Unavailable
        ));
    }
}
