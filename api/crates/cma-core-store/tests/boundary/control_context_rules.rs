use cma_core_store::operation_rules::control_context_rules::*;
use cma_sandbox_domain::status::SandboxStatus;

const IDENTITY: ControlSubject<'static> = ControlSubject {
    agent: "agent",
    owner: "owner",
    worktree: "worktree",
    workspace: "workspace",
    sandbox: "sandbox",
};

#[test]
fn stored_text_requires_presence_and_equality() {
    assert!(stored_text(Some("text"), "text"));
    assert!(!stored_text(Some("other"), "text"));
    assert!(!stored_text(None, "text"));
}

#[test]
fn receipt_subject_requires_exact_links_and_revision() {
    let own = IDENTITY;
    assert!(receipt_subject_matches(&own, &own, 7, 7));
    assert!(receipt_subject_matches(&own, &own, 6, 7));
    assert!(!receipt_subject_matches(&own, &own, 8, 7));
    assert!(!receipt_subject_matches(&own, &own, -1, 7));
    for foreign in [
        ControlSubject {
            agent: "other",
            ..own
        },
        ControlSubject {
            owner: "other",
            ..own
        },
        ControlSubject {
            sandbox: "other",
            ..own
        },
        ControlSubject {
            workspace: "other",
            ..own
        },
        ControlSubject {
            worktree: "other",
            ..own
        },
    ] {
        assert!(!receipt_subject_matches(&foreign, &own, 7, 7));
    }
}

#[test]
fn target_checks_precede_parent_reads() {
    use TargetRefusal::*;
    let id = IDENTITY;
    let wrong_key = ControlSubject {
        agent: "other",
        owner: "other",
        ..id
    };
    let wrong_owner = ControlSubject {
        owner: "other",
        workspace: "other",
        ..id
    };
    let wrong_tree = ControlSubject {
        worktree: "other",
        ..id
    };
    let wrong_workspace = ControlSubject {
        workspace: "other",
        ..id
    };
    let wrong_sandbox = ControlSubject {
        sandbox: "other",
        ..id
    };
    for (requested, revision, next_fence, expected) in [
        (wrong_key, 0, 0, Some(Identity)),
        (wrong_owner, 0, 0, Some(Owner)),
        (wrong_tree, 0, 1, Some(Counters)),
        (wrong_sandbox, 1, 0, Some(Counters)),
        (wrong_tree, 1, 1, Some(Lineage)),
        (wrong_workspace, 1, 1, Some(Lineage)),
        (wrong_sandbox, 1, 1, Some(Lineage)),
        (id, 1, 1, None),
    ] {
        assert_eq!(
            target_refusal(&id, (revision, next_fence), &requested),
            expected
        );
    }
}

#[test]
fn each_link_and_owner_must_match_the_agent_row() {
    let tree = WorktreeRow {
        id: "worktree",
        agent: Some("agent"),
        owner: "owner",
        workspace: "workspace",
        sandbox: "sandbox",
    };
    let parents = ParentRows {
        worktree: tree,
        workspace: ("workspace", "sandbox", "owner"),
        sandbox: ("sandbox", "owner"),
    };
    assert!(parents_match(&IDENTITY, &parents));
    for worktree in [
        WorktreeRow {
            id: "other",
            ..tree
        },
        WorktreeRow {
            agent: None,
            ..tree
        },
        WorktreeRow {
            agent: Some("other"),
            ..tree
        },
        WorktreeRow {
            owner: "other",
            ..tree
        },
        WorktreeRow {
            workspace: "other",
            ..tree
        },
        WorktreeRow {
            sandbox: "other",
            ..tree
        },
    ] {
        assert!(!parents_match(
            &IDENTITY,
            &ParentRows {
                worktree,
                ..parents
            }
        ));
    }
    for workspace in [
        ("other", "sandbox", "owner"),
        ("workspace", "other", "owner"),
        ("workspace", "sandbox", "other"),
    ] {
        assert!(!parents_match(
            &IDENTITY,
            &ParentRows {
                workspace,
                ..parents
            }
        ));
    }
    for sandbox in [("other", "owner"), ("sandbox", "other")] {
        assert!(!parents_match(
            &IDENTITY,
            &ParentRows { sandbox, ..parents }
        ));
    }
}

#[test]
fn joined_parent_reads_keep_first_refusal() {
    use WorkerParentFailure::{Missing, Read};
    for (sandbox, workspace, worktree, expected) in [
        (Ok(None), Err("workspace"), Err("worktree"), Err(Missing)),
        (
            Err("sandbox"),
            Ok(None),
            Err("worktree"),
            Err(Read("sandbox")),
        ),
        (Ok(Some(1)), Ok(None), Err("worktree"), Err(Missing)),
        (
            Ok(Some(1)),
            Err("workspace"),
            Ok(None),
            Err(Read("workspace")),
        ),
        (Ok(Some(1)), Ok(Some(2)), Ok(None), Err(Missing)),
        (
            Ok(Some(1)),
            Ok(Some(2)),
            Err("worktree"),
            Err(Read("worktree")),
        ),
        (Ok(Some(1)), Ok(Some(2)), Ok(Some(3)), Ok((1, 2, 3))),
    ] {
        assert_eq!(worker_parent_reads(sandbox, workspace, worktree), expected);
    }
}

#[test]
fn checkout_preserves_links_and_the_exact_unused_exception() {
    let valid = ControlCheckout {
        path: "/workspace/.worktrees/name",
        canonical_path: "/workspace/.worktrees/name",
        branch: "cma/name",
        legacy_branch: "cma/name",
        resolved_commit: None,
        base_commit: "",
        agent_origin: Some("launch"),
        sandbox_origin: Some("launch"),
        no_runtime_effects: true,
    };
    assert!(worker_checkout(valid));
    for wrong in [
        ControlCheckout {
            path: "/workspace/.worktrees/other",
            ..valid
        },
        ControlCheckout {
            branch: "cma/other",
            ..valid
        },
        ControlCheckout {
            no_runtime_effects: false,
            ..valid
        },
        ControlCheckout {
            sandbox_origin: Some("other"),
            ..valid
        },
        ControlCheckout {
            sandbox_origin: None,
            ..valid
        },
        ControlCheckout {
            agent_origin: None,
            ..valid
        },
        ControlCheckout {
            base_commit: "another",
            ..valid
        },
    ] {
        assert!(!worker_checkout(wrong));
    }
    assert!(worker_checkout(ControlCheckout {
        base_commit: "current",
        resolved_commit: Some("current"),
        no_runtime_effects: false,
        ..valid
    }));
    for (ending, permit) in [
        ("a".repeat(64), true),
        ("a".repeat(63), false),
        ("a".repeat(65), false),
        ("A".repeat(64), false),
        ("g".repeat(64), false),
        ("é".repeat(32), false),
    ] {
        let branch = format!("cma/name-{ending}");
        assert_eq!(
            worker_checkout(ControlCheckout {
                branch: &branch,
                ..valid
            }),
            permit
        );
    }
}

#[test]
fn rotation_precedes_the_checkpoint_hold() {
    use SandboxStatus::{Active, Rotating};
    use WorkerContextHold::*;
    for (status, restored, checkpoint, expected) in [
        (Rotating, None, true, CheckRestoredConnection),
        (Rotating, Some(false), true, RuntimeUpdate),
        (Rotating, Some(true), true, Checkpoint),
        (Rotating, Some(true), false, Ready),
        (Active, None, true, Checkpoint),
        (Active, None, false, Ready),
    ] {
        assert_eq!(worker_context_hold(status, restored, checkpoint), expected);
    }
}
