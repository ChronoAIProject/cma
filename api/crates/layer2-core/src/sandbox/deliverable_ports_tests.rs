use super::*;
use crate::budget::BudgetError;
use crate::resource_access::{MembershipError, ResourceAccessStoreError, ResourceOwner};
use crate::sandbox::{
    AgentCreationOrigin, AgentCreationProvenance, AgentOrigin, RuntimeCapacityError,
    SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus,
};
use crate::{SandboxId, SubjectId, WorkspaceId, WorktreeId};
use cma_documents::deliverable_receipt::{deliverable_task_save_action, DeliverableTaskSaveAction};

#[test]
fn file_status_uses_the_original_nested_error_variant() {
    use ObservedDeliverableFailure::*;
    for (error, expected) in [
        (AgentFileError::NotFound, FileMissing),
        (AgentFileError::TooLarge, FileTooLarge),
        (AgentFileError::NotReady, FileNotReady),
        (
            AgentFileError::RuntimeCapacity(RuntimeCapacityError::Stream),
            Other,
        ),
        (
            AgentFileError::RuntimeCapacity(RuntimeCapacityError::Request),
            Other,
        ),
        (AgentFileError::CreditRestricted, Other),
        (AgentFileError::Invalid, Other),
        (AgentFileError::NameTooLong, Other),
        (AgentFileError::Conflict, Other),
        (AgentFileError::RenameDisabled, Other),
        (AgentFileError::NameTaken, Other),
        (AgentFileError::RenamePermission, Other),
        (AgentFileError::Unsupported, Other),
        (AgentFileError::Unavailable, Other),
    ] {
        assert_eq!(AgentDeliverablePorts::file_failure(&error), expected);
    }

    for (error, refused) in [
        (ResourceAccessError::Access(AccessError::NotFound), true),
        (ResourceAccessError::Access(AccessError::Forbidden), true),
        (
            ResourceAccessError::Access(AccessError::RevalidationRequired),
            false,
        ),
        (
            ResourceAccessError::Access(AccessError::UnsafeInteractiveShare),
            false,
        ),
        (ResourceAccessError::OwnerAgentSandboxMissing, false),
        (ResourceAccessError::AccountDeletionInProgress, false),
        (
            ResourceAccessError::Store(ResourceAccessStoreError::NotFound),
            false,
        ),
        (
            ResourceAccessError::Store(ResourceAccessStoreError::Unavailable),
            false,
        ),
        (
            ResourceAccessError::Membership(MembershipError::NotMember),
            false,
        ),
    ] {
        assert_eq!(AgentDeliverablePorts::artifact_refused(&error), refused);
        let expected = if refused { FileAccessRefused } else { Other };
        assert_eq!(
            AgentDeliverablePorts::file_failure(&AgentFileError::Access(error)),
            expected
        );
    }
}

#[test]
fn runtime_authentication_discloses_only_unavailability() {
    assert!(matches!(
        runtime_refusal(AgentAccessError::Unavailable),
        DeliverableRuntimeRefusal::Unavailable
    ));
    for error in [
        AgentAccessError::AccountDeletionInProgress,
        AgentAccessError::NotFound,
        AgentAccessError::Forbidden,
        AgentAccessError::OwnerAuthorityRequired,
        AgentAccessError::ServiceConnectionRequired,
        AgentAccessError::Invalid,
        AgentAccessError::Conflict,
        AgentAccessError::StaleGithubApproval,
        AgentAccessError::CatalogUnlisted,
        AgentAccessError::CatalogChanged,
        AgentAccessError::CatalogSlugCollision,
        AgentAccessError::CatalogUnavailable,
    ] {
        assert!(matches!(
            runtime_refusal(error),
            DeliverableRuntimeRefusal::NotFound
        ));
    }
}

#[test]
fn only_a_real_store_revision_conflict_retries_task_delivery() {
    use DeliverableTaskSaveAction as Action;
    use SandboxStoreError::*;

    assert_eq!(task_save_observation(Ok(())), DeliverableTaskSave::Saved);
    assert_eq!(
        task_save_observation(Err(Conflict)),
        DeliverableTaskSave::Conflict
    );
    assert_eq!(
        task_save_observation(Err(NotFound)),
        DeliverableTaskSave::NotFound
    );
    assert_eq!(
        deliverable_task_save_action(1, task_save_observation(Ok(()))),
        Action::ReadBack
    );
    assert_eq!(
        deliverable_task_save_action(1, task_save_observation(Err(NotFound))),
        Action::NotFound
    );
    for (attempt, expected) in [
        (1, Action::Retry),
        (2, Action::Retry),
        (3, Action::Exhausted),
    ] {
        assert_eq!(
            deliverable_task_save_action(attempt, task_save_observation(Err(Conflict))),
            expected
        );
    }

    for error in [
        AccountDeletionInProgress,
        Budget(BudgetError::OwnerExhausted),
        CreditRestricted,
        AdmissionPaused,
        SessionCapacityUnavailable,
        TransactionCleanupCapacityExhausted,
        Duplicate,
        AuthorityEnded,
        CheckpointInProgress,
        LifecycleBusy {
            status: SandboxStatus::Active,
            reason: SandboxLifecycleBlocker::WorkInProgress,
        },
        SequenceConflict,
        CaptureAdvanced,
        CommandOutputMismatch,
        AgentLogCapacityExceeded,
        LimitReached {
            limit: 1,
            live: 1,
            usage: SandboxQuotaUsage::default(),
        },
        GlobalCapacityReached,
        SandboxNotReady,
        RetainedRuntimeUnverified,
        WorkspaceRemovalSandboxPaused,
        WorkspaceNameConflict,
        WorkspaceLimitReached { limit: 1, live: 1 },
        WorkspaceHasLiveAgents,
        WorkspaceOriginConflict,
        WorkspaceRecoveryConflict,
        SandboxOriginConflict,
        WorkspaceNotReady,
        AgentLimitReached { limit: 1, live: 1 },
        FirstMessageAttributionInvalid,
        AgentCreationConflict,
        InvalidPage,
        InvalidTransaction("fixture"),
        Unavailable("fixture".into()),
        AgentMessageUpdateUnpublished("fixture".into()),
        Corrupt("fixture".into()),
    ] {
        let name = format!("{error:?}");
        let observed = task_save_observation(Err(error));
        assert_eq!(observed, DeliverableTaskSave::Unavailable, "{name}");
        assert_eq!(
            deliverable_task_save_action(1, observed),
            Action::Unavailable,
            "{name}"
        );
    }
}

#[test]
fn runtime_readback_keeps_creation_provenance_as_well_as_requester_keys() {
    struct NoAuthentication;

    #[async_trait]
    impl AgentAccessToolAuthenticator for NoAuthentication {
        async fn authenticate_setup(&self, _: &str) -> Result<(), AgentAccessError> {
            panic!("readback comparison must not authenticate")
        }

        async fn authenticate(&self, _: &str) -> Result<AgentAccessRequester, AgentAccessError> {
            panic!("readback comparison must not authenticate")
        }
    }

    let adapter: &dyn AgentAccessToolAuthenticator = &NoAuthentication;
    let agent = AgentId("agent".into());
    let owner = SubjectId::new("owner");
    let sandbox = SandboxId("sandbox".into());
    let original = AgentAccessRequester {
        agent_id: agent.clone(),
        owner: owner.clone(),
        sandbox_id: sandbox.clone(),
        conversation: "conversation".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "version".into(),
            provision_generation: Some(1),
            bound_at: "bound".into(),
        },
        creation: AgentCreationProvenance {
            schema_version: 1,
            agent_id: agent,
            agent_created_at: "agent-created".into(),
            sandbox_id: sandbox,
            sandbox_created_at: "sandbox-created".into(),
            workspace_id: WorkspaceId("workspace".into()),
            worktree_id: WorktreeId("worktree".into()),
            owner: ResourceOwner::Person { subject: owner },
            creation_origin: AgentCreationOrigin::Manual,
            created_by: None,
            provisioning_origin: AgentOrigin::Manual,
            creation_fingerprint: "fingerprint".into(),
        },
    };
    assert!(matches_runtime_readback(&original, &original.clone()));
    assert!(adapter.matches_readback(&original, &original.clone()));
    let mut changed = original.clone();
    changed.creation.creation_origin = AgentCreationOrigin::LegacyUnknown;
    assert!(!matches_runtime_readback(&original, &changed));
    assert!(!adapter.matches_readback(&original, &changed));
    let mut changed = original.clone();
    changed.creation.schema_version += 1;
    assert!(!matches_runtime_readback(&original, &changed));
    assert!(!adapter.matches_readback(&original, &changed));
    let mut changed = original.clone();
    changed.runtime.boot_id = None;
    assert!(!matches_runtime_readback(&original, &changed));
    assert!(!adapter.matches_readback(&original, &changed));
}
