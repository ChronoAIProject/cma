use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_sandbox_ops::close_proof_purpose::CloseProofPurpose;
use cma_sandbox_ops::{agent_process_proof::stop_matches_runtime, retained_control_rules::*};
use layer2_core::{
    sandbox::store::{AgentRuntimeLineage, AgentStopReceipt},
    AgentId, WorkspaceId,
};

use super::retained_agent_fixture;

#[test]
fn restart_store_error_preserves_every_raw_variant() {
    use cma_sandbox_ops::retained_restart_observation::restart_store_error;
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::AgentServiceError;

    assert_eq!(
        restart_store_error(SandboxStoreError::Conflict),
        AgentServiceError::ControlConflict
    );
    for error in sandbox_store_errors_except_conflict() {
        let expected = AgentServiceError::Unavailable(error.to_string());
        assert_eq!(restart_store_error(error), expected);
    }
}

pub(super) fn sandbox_store_errors_except_conflict(
) -> [layer2_core::sandbox::store::SandboxStoreError; 34] {
    use layer2_core::budget::BudgetError;
    use layer2_core::sandbox::store::SandboxStoreError::*;
    use layer2_core::sandbox::{SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus};

    [
        AccountDeletionInProgress,
        Budget(BudgetError::OwnerExhausted),
        AdmissionPaused,
        SessionCapacityUnavailable,
        TransactionCleanupCapacityExhausted,
        NotFound,
        Duplicate,
        AuthorityEnded,
        CheckpointInProgress,
        LifecycleBusy {
            status: SandboxStatus::Reviving,
            reason: SandboxLifecycleBlocker::WorkInProgress,
        },
        SequenceConflict,
        CaptureAdvanced,
        CommandOutputMismatch,
        AgentLogCapacityExceeded,
        LimitReached {
            limit: 2,
            live: 3,
            usage: SandboxQuotaUsage {
                active: 3,
                ..SandboxQuotaUsage::default()
            },
        },
        GlobalCapacityReached,
        SandboxNotReady,
        RetainedRuntimeUnverified,
        WorkspaceRemovalSandboxPaused,
        WorkspaceNameConflict,
        WorkspaceLimitReached { limit: 2, live: 3 },
        WorkspaceHasLiveAgents,
        WorkspaceOriginConflict,
        WorkspaceRecoveryConflict,
        SandboxOriginConflict,
        WorkspaceNotReady,
        AgentLimitReached { limit: 2, live: 3 },
        FirstMessageAttributionInvalid,
        AgentCreationConflict,
        InvalidPage,
        InvalidTransaction("invariant"),
        Unavailable("connection interrupted".into()),
        AgentMessageUpdateUnpublished("update receipt missing".into()),
        Corrupt("bad receipt".into()),
    ]
}

#[tokio::test]
async fn restart_observation_refuses_before_read_and_preserves_store_error() {
    use cma_sandbox_ops::retained_restart_observation::{prove_closed, RestartStopEvidence};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::{Agent, AgentServiceError, Sandbox, WorkspaceStatus};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RecordingReader {
        calls: AtomicUsize,
        next: std::sync::Mutex<Option<Result<Option<RestartStopEvidence>, SandboxStoreError>>>,
    }

    impl RecordingReader {
        async fn read_stop(
            &self,
            agent: &Agent,
            sandbox: &Sandbox,
        ) -> Result<Option<RestartStopEvidence>, SandboxStoreError> {
            assert_eq!(agent.sandbox_id, sandbox.id);
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.next.lock().unwrap().take().unwrap()
        }
    }

    let (agent, sandbox, mut workspace, worktree) = close_proof_parents();
    let reader = RecordingReader {
        calls: AtomicUsize::new(0),
        next: std::sync::Mutex::new(Some(Err(SandboxStoreError::Conflict))),
    };
    workspace.status = WorkspaceStatus::Removing;
    assert!(matches!(
        prove_closed(
            &agent,
            &sandbox,
            &workspace,
            &worktree,
            reader.read_stop(&agent, &sandbox)
        )
        .await,
        Err(AgentServiceError::ControlConflict),
    ));
    assert_eq!(reader.calls.load(Ordering::SeqCst), 0);

    workspace.status = WorkspaceStatus::Ready;
    assert!(matches!(
        prove_closed(
            &agent,
            &sandbox,
            &workspace,
            &worktree,
            reader.read_stop(&agent, &sandbox)
        )
        .await,
        Err(AgentServiceError::ControlConflict),
    ));
    assert_eq!(reader.calls.load(Ordering::SeqCst), 1);

    *reader.next.lock().unwrap() = Some(Err(SandboxStoreError::Unavailable("fixture".into())));
    let result = prove_closed(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        reader.read_stop(&agent, &sandbox),
    )
    .await;
    assert!(matches!(result, Err(AgentServiceError::Unavailable(_))));

    *reader.next.lock().unwrap() = Some(Ok(None));
    let result = prove_closed(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        reader.read_stop(&agent, &sandbox),
    )
    .await;
    assert!(matches!(result, Err(AgentServiceError::ControlConflict)));

    let runtime = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: 2,
        home_identity: "retained-home".into(),
        boot_id: "retained-boot".into(),
    };
    let stop = AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: workspace.id.clone(),
        runtime: AgentRuntimeLineage {
            generation: 1,
            ..runtime.clone()
        },
        operation_id: "original-stop".into(),
        originating_fence: 7,
        completed_at: agent.updated_at.clone(),
    };
    *reader.next.lock().unwrap() = Some(Ok(Some(RestartStopEvidence {
        conversation_id: "original-conversation".into(),
        stop: stop.clone(),
        qualified_runtime: Some(runtime.clone()),
    })));
    let result = prove_closed(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        reader.read_stop(&agent, &sandbox),
    )
    .await
    .unwrap();
    assert_eq!(result.conversation_id, "original-conversation");
    assert_eq!(result.stop, stop);
    assert_eq!(result.qualified_runtime, Some(runtime));
    assert_eq!(result.sandbox_revision, sandbox.revision);
    assert_eq!(result.workspace_revision, workspace.revision);
    assert_eq!(result.worktree_revision, worktree.revision);
    assert_eq!(reader.calls.load(Ordering::SeqCst), 4);
}

#[test]
fn restart_uses_original_stop_or_exact_missing_evidence_refusal() {
    assert_eq!(
        restart_stop_evidence(Some("original"), true, true),
        Ok("original")
    );
    assert_eq!(
        restart_stop_evidence(None::<u64>, false, true),
        Err(MissingRestartStop::TurnUnsettled),
    );
    assert_eq!(
        restart_stop_evidence(None::<u64>, true, false),
        Err(MissingRestartStop::TurnUnsettled),
    );
    assert_eq!(
        restart_stop_evidence(None::<u64>, false, false),
        Err(MissingRestartStop::ControlConflict),
    );
}

#[test]
fn parent_projection_preserves_stop_and_restart_admission() {
    use cma_sandbox_ops::agent_process_proof::parents_permit_close_proof;
    use layer2_core::SubjectId;

    let (agent, mut sandbox, mut workspace, mut worktree) = close_proof_parents();
    for purpose in [
        CloseProofPurpose::AdmitRestart,
        CloseProofPurpose::SettleStop,
    ] {
        assert!(parents_permit_close_proof(
            &agent, &sandbox, &workspace, &worktree, purpose
        ));
    }
    sandbox.status = SandboxStatus::Paused;
    assert!(!parents_permit_close_proof(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        CloseProofPurpose::SettleStop
    ));
    sandbox.status = SandboxStatus::Active;
    workspace.status = WorkspaceStatus::Removing;
    assert!(parents_permit_close_proof(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        CloseProofPurpose::SettleStop
    ));
    assert!(!parents_permit_close_proof(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        CloseProofPurpose::AdmitRestart
    ));
    worktree.owner = SubjectId("replacement".into());
    assert!(!parents_permit_close_proof(
        &agent,
        &sandbox,
        &workspace,
        &worktree,
        CloseProofPurpose::SettleStop
    ));
}

fn close_proof_parents() -> (
    layer2_core::sandbox::Agent,
    layer2_core::sandbox::Sandbox,
    layer2_core::sandbox::Workspace,
    layer2_core::sandbox::Worktree,
) {
    use layer2_core::{
        profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot},
        sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
            Worktree, WorktreeStatus,
        },
        WorkspaceProfileId,
    };

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut agent = retained_agent_fixture::agent_fixture();
    agent.sandbox_id = sandbox.id.clone();
    let workspace = Workspace {
        id: agent.workspace_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("profile".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                name: "workspace".into(),
                location: WorkspaceLocation::Directory {
                    name: "workspace".into(),
                },
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "workspace".into(),
        path: "/home/cma/workspace".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(agent.updated_at.clone()),
        next_worktree_number: 2,
        created_at: agent.created_at.clone(),
        ready_at: Some(agent.updated_at.clone()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/workspace/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };

    (agent, sandbox, workspace, worktree)
}

#[test]
fn close_parent_authority_rule() {
    let facts = || CloseParents {
        agent_sandbox: "sandbox",
        agent_owner: "owner",
        agent_workspace: "workspace",
        sandbox: "sandbox",
        sandbox_owner: "owner",
        sandbox_status: SandboxStatus::Active,
        operation_pending: false,
        runtime_present: true,
        workspace: "workspace",
        workspace_sandbox: "sandbox",
        workspace_owner: "owner",
        workspace_status: WorkspaceStatus::Ready,
        purpose: CloseProofPurpose::AdmitRestart,
    };
    assert!(close_parent_authority(facts()));
    assert!(close_parent_authority(CloseParents {
        workspace_status: WorkspaceStatus::Removing,
        purpose: CloseProofPurpose::SettleStop,
        ..facts()
    }));
    for refused in [
        CloseParents {
            workspace_status: WorkspaceStatus::Removing,
            ..facts()
        },
        CloseParents {
            operation_pending: true,
            ..facts()
        },
        CloseParents {
            sandbox_status: SandboxStatus::Paused,
            ..facts()
        },
        CloseParents {
            runtime_present: false,
            ..facts()
        },
        CloseParents {
            agent_sandbox: "other",
            ..facts()
        },
        CloseParents {
            sandbox_owner: "other",
            ..facts()
        },
        CloseParents {
            workspace: "other",
            ..facts()
        },
        CloseParents {
            workspace_sandbox: "other",
            ..facts()
        },
        CloseParents {
            workspace_owner: "other",
            ..facts()
        },
    ] {
        assert!(!close_parent_authority(refused));
    }
}

#[test]
fn stop_runtime_binding_rule() {
    assert!(stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(7),
        7,
        Some("boot"),
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(7),
        7,
        None,
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(8),
        7,
        Some("boot"),
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "other",
        "sandbox",
        Some(7),
        7,
        Some("boot"),
        "boot"
    ));
}

#[test]
fn stop_home_identity_rule() {
    assert!(stop_home_identity(Some("home"), "home"));
    assert!(!stop_home_identity(None, "home"));
    assert!(!stop_home_identity(Some("other"), "home"));
}

#[test]
fn stop_receipt_matches_current_home_and_boot() {
    let (mut sandbox, status) = super::runtime_authority_fixture();
    let mut stop = AgentStopReceipt {
        agent_id: AgentId("agent".into()),
        workspace_id: WorkspaceId("workspace".into()),
        runtime: AgentRuntimeLineage {
            sandbox_id: sandbox.id.clone(),
            generation: status.generation,
            boot_id: status.boot_id,
            home_identity: status.home_identity,
        },
        operation_id: "stop".into(),
        originating_fence: 1,
        completed_at: "2026-09-05T00:00:00Z".into(),
    };
    assert!(stop_matches_runtime(&stop, &sandbox));
    stop.runtime.boot_id = "b".repeat(32);
    assert!(!stop_matches_runtime(&stop, &sandbox));
    stop.runtime.boot_id = "a".repeat(32);
    sandbox.lifecycle.home = None;
    assert!(!stop_matches_runtime(&stop, &sandbox));
}

#[test]
fn missing_restart_stop_rule() {
    use MissingRestartStop::*;
    assert_eq!(missing_restart_stop(true, true), TurnUnsettled);
    assert_eq!(missing_restart_stop(true, false), TurnUnsettled);
    assert_eq!(missing_restart_stop(false, true), TurnUnsettled);
    assert_eq!(missing_restart_stop(false, false), ControlConflict);
}

#[test]
fn retained_grant_owner_rule() {
    assert!(retained_grant_owner("owner", 4, "owner", 4));
    assert!(!retained_grant_owner("owner", 5, "owner", 4));
    assert!(!retained_grant_owner("other", 4, "owner", 4));
}

#[test]
fn retained_grant_capacity_rule() {
    assert!(retained_grant_capacity(1000, 2048, 1000, 2048, true));
    assert!(!retained_grant_capacity(1000, 2048, 1000, 4096, true));
    assert!(!retained_grant_capacity(1000, 2048, 2000, 2048, true));
    assert!(!retained_grant_capacity(1000, 2048, 1000, 2048, false));
}

#[test]
fn retained_predecessor_allowed_rule() {
    assert!(retained_predecessor_allowed(true, true));
    assert!(!retained_predecessor_allowed(true, false));
    assert!(!retained_predecessor_allowed(false, true));
}

#[test]
fn retained_grant_proposal_rule() {
    let proposal = || RetainedProposal {
        sandbox: "sandbox",
        owner: "owner",
        sandbox_revision: 4,
        policy_revision: 3,
        journal_recovery: false,
    };
    assert!(retained_grant_proposal(proposal(), proposal()));
    for refused in [
        RetainedProposal {
            sandbox: "other",
            ..proposal()
        },
        RetainedProposal {
            owner: "other",
            ..proposal()
        },
        RetainedProposal {
            sandbox_revision: 5,
            ..proposal()
        },
        RetainedProposal {
            policy_revision: 4,
            ..proposal()
        },
        RetainedProposal {
            journal_recovery: true,
            ..proposal()
        },
    ] {
        assert!(!retained_grant_proposal(proposal(), refused));
    }
}

#[test]
fn retained_policy_open_rule() {
    assert!(retained_policy_open(false, false));
    assert!(retained_policy_open(true, true));
    assert!(!retained_policy_open(true, false));
}

#[test]
fn retained_redemption_refusal_rule() {
    assert_eq!(
        retained_redemption_refusal(true, Some("closed"), "conflict"),
        "closed"
    );
    assert_eq!(
        retained_redemption_refusal(true, None, "conflict"),
        "conflict"
    );
    assert_eq!(
        retained_redemption_refusal(false, Some("closed"), "unavailable"),
        "unavailable"
    );
}
