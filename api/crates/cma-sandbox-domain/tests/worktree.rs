use cma_sandbox_domain::status::WorktreeStatus;
use cma_sandbox_domain::worktree::Worktree;
use cma_sandbox_domain::SandboxModelError;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

fn retained() -> Worktree {
    Worktree {
        id: WorktreeId("wkt_fixture".into()),
        workspace_id: WorkspaceId("wks_fixture".into()),
        sandbox_id: SandboxId("sbx_fixture".into()),
        owner: SubjectId("owner".into()),
        name: "wt-3".into(),
        path: "/home/cma/workspace/.worktrees/wt-3".into(),
        branch: "cma/wt-3".into(),
        base_commit: "recorded".into(),
        status: WorktreeStatus::Creating,
        agent_id: Some(AgentId("agt_fixture".into())),
        revision: 38,
    }
}

#[test]
fn worktree_removal_checks_status_then_advances_one_revision() {
    let mut tree = retained();
    let expected = Worktree {
        status: WorktreeStatus::Removing,
        revision: 39,
        ..tree.clone()
    };
    tree.remove_abandoned_agent_worktree().unwrap();
    assert_eq!(tree, expected);

    let mut orphan = Worktree {
        agent_id: None,
        revision: u64::MAX,
        ..retained()
    };
    let before = orphan.clone();
    assert_eq!(
        orphan.remove_abandoned_agent_worktree(),
        Err(SandboxModelError::InvalidValue { field: "worktree" })
    );
    assert_eq!(orphan, before);
    orphan.agent_id = Some(AgentId("agt_fixture".into()));
    let before = orphan.clone();
    assert_eq!(
        orphan.remove_abandoned_agent_worktree(),
        Err(SandboxModelError::InvalidValue {
            field: "worktree.revision"
        })
    );
    assert_eq!(orphan, before);

    assert!(matches!(
        orphan.transition(WorktreeStatus::Removed),
        Err(SandboxModelError::InvalidTransition {
            resource: "worktree",
            ..
        })
    ));
    assert_eq!(orphan, before);
}

#[test]
fn worktree_add_evidence_requires_the_original_effect() {
    use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentEffect};
    use cma_sandbox_domain::worktree_recovery_records::WorktreeAddFailureEvidence;

    for effect in [
        AgentEffect::AddWorktree,
        AgentEffect::MaterializeHome,
        AgentEffect::OpenConversation,
        AgentEffect::CloseProcess,
        AgentEffect::RemoveHome,
        AgentEffect::RemoveWorktree,
    ] {
        let debt = AgentCleanupDebt {
            effect,
            operation_id: "add-original".into(),
            request_sha256: "recorded-digest".into(),
        };
        let accepted = WorktreeAddFailureEvidence::from_debt(&debt);
        if effect == AgentEffect::AddWorktree {
            assert_eq!(
                serde_json::to_value(accepted.unwrap()).unwrap(),
                serde_json::json!({
                    "step": "add_worktree",
                    "operation_id": "add-original",
                    "request_sha256": "recorded-digest",
                }),
            );
        } else {
            assert_eq!(accepted, None, "{effect:?}");
        }
    }
}

#[test]
fn worktree_recovery_matches_exact_path_and_receipt() {
    use cma_sandbox_domain::agent_work::AgentCleanupDebt;
    use cma_sandbox_domain::worktree_recovery_identity::worktree_digest_length;
    use cma_sandbox_domain::worktree_recovery_records::{
        worktree_add_digest, WorktreeAddFailureEvidence,
    };

    let mut worktree = retained();
    let name = "wörk:space";
    worktree.path = "/home/cma/wörk:space/.worktrees/wt-3".into();
    let original = "5e104a75438e2c5d0cc108ae9509fd703459cf610b658bc6b3512587526859e1";
    assert_eq!(worktree_add_digest(name, &worktree), original);
    let evidence = |operation: &str, digest: &str| {
        WorktreeAddFailureEvidence::from_debt(&AgentCleanupDebt::worktree(
            operation.into(),
            digest.into(),
        ))
        .unwrap()
    };
    let valid = evidence("worktree:wörk:space:wt-3:add:v1", original);
    assert!(valid.matches(&worktree, name));
    assert!(valid.matches_recorded_worktree(&worktree));
    assert!(!evidence("worktree:wörk:space:wt-3:add:v2", original).matches(&worktree, name));
    assert!(!evidence("worktree:wörk:space:wt-3:add:v1", "changed").matches(&worktree, name));
    worktree.base_commit = "changed".into();
    assert!(!valid.matches_recorded_worktree(&worktree));
    worktree.base_commit = "recorded".into();
    for path in [
        "/other/wörk:space/.worktrees/wt-3",
        "/home/cma//.worktrees/wt-3",
        "/home/cma/wörk:space/worktrees/wt-3",
        "/home/cma/wörk:space/.worktrees/wt-30",
    ] {
        worktree.path = path.into();
        assert!(!valid.matches_recorded_worktree(&worktree), "{path}");
    }
    assert_eq!(worktree_digest_length(0), [0, 0, 0, 0]);
    assert_eq!(worktree_digest_length(258), [0, 0, 1, 2]);
    assert_eq!(worktree_digest_length(usize::MAX), [255; 4]);
}

#[test]
fn creation_worktree_keeps_the_first_retained_original() {
    use cma_sandbox_domain::agent_work::AgentCleanupDebt;
    use cma_sandbox_domain::typed_failure::TypedFailure;
    use cma_sandbox_domain::worktree_recovery_records::{
        creation_worktree_from_recoveries, AgentWorktreeRecovery, WorktreeAddFailureEvidence,
    };

    let current = WorktreeId("wkt_current".into());
    let creation_worktree = WorktreeId("wkt_creation".into());
    let intermediate_worktree = WorktreeId("wkt_intermediate".into());
    let retained_recovery = |original: WorktreeId, successor: WorktreeId| AgentWorktreeRecovery {
        operation_id: "recover".into(),
        requested_by: SubjectId("owner".into()),
        admitted_at: "2026-01-01T00:00:00Z".into(),
        original_worktree: Worktree {
            id: original,
            ..retained()
        },
        original_failure: TypedFailure {
            class: "failed".into(),
            detail: "retained".into(),
        },
        original_cleanup_debt: WorktreeAddFailureEvidence::from_debt(&AgentCleanupDebt::worktree(
            "add-original".into(),
            "recorded-digest".into(),
        ))
        .unwrap(),
        original_agent_revision: 2,
        original_log_sequence: 3,
        original_next_fence: 4,
        successor_worktree_id: successor,
    };

    assert!(std::ptr::eq(
        creation_worktree_from_recoveries(&current, &[]),
        &current,
    ));
    let retained = [
        retained_recovery(creation_worktree.clone(), intermediate_worktree.clone()),
        retained_recovery(intermediate_worktree, current.clone()),
    ];
    let selected = creation_worktree_from_recoveries(&current, &retained);
    assert_eq!(selected, &creation_worktree);
    assert!(std::ptr::eq(selected, &retained[0].original_worktree.id));
}
