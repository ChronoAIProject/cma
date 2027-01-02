use cma_core_store::operation_rules::control_context_rules::*;
use cma_sandbox_domain::status::SandboxStatus;

const IDENTITY: ControlIdentity<'static> = ControlIdentity {
    agent: "agent",
    owner: "owner",
    worktree: "worktree",
    workspace: "workspace",
    sandbox: "sandbox",
};

#[test]
fn target_checks_precede_parent_reads() {
    use ControlTargetCheck::*;
    let id = IDENTITY;
    let wrong_key = ControlIdentity {
        agent: "other",
        owner: "other",
        ..id
    };
    let wrong_owner = ControlIdentity {
        owner: "other",
        workspace: "other",
        ..id
    };
    let wrong_tree = ControlIdentity {
        worktree: "other",
        ..id
    };
    let wrong_workspace = ControlIdentity {
        workspace: "other",
        ..id
    };
    let wrong_sandbox = ControlIdentity {
        sandbox: "other",
        ..id
    };
    for (requested, revision, next_fence, expected) in [
        (wrong_key, 0, 0, WrongKey),
        (wrong_owner, 0, 0, NotFound),
        (wrong_tree, 0, 1, InvalidCounter),
        (wrong_sandbox, 1, 0, InvalidCounter),
        (wrong_tree, 1, 1, Conflict),
        (wrong_workspace, 1, 1, Conflict),
        (wrong_sandbox, 1, 1, Conflict),
        (id, 1, 1, Exact),
    ] {
        assert_eq!(
            control_target(id, requested, revision, next_fence),
            expected
        );
    }
}

#[test]
fn each_link_and_owner_must_match_the_agent_row() {
    let valid = ControlParents {
        worktree: "worktree",
        worktree_agent: Some("agent"),
        worktree_owner: "owner",
        worktree_workspace: "workspace",
        worktree_sandbox: "sandbox",
        workspace: "workspace",
        workspace_owner: "owner",
        workspace_sandbox: "sandbox",
        sandbox: "sandbox",
        sandbox_owner: "owner",
    };
    assert!(control_parent_links(IDENTITY, valid));
    for wrong in [
        ControlParents {
            worktree: "other",
            ..valid
        },
        ControlParents {
            worktree_agent: None,
            ..valid
        },
        ControlParents {
            worktree_agent: Some("other"),
            ..valid
        },
        ControlParents {
            worktree_owner: "other",
            ..valid
        },
        ControlParents {
            worktree_workspace: "other",
            ..valid
        },
        ControlParents {
            worktree_sandbox: "other",
            ..valid
        },
        ControlParents {
            workspace: "other",
            ..valid
        },
        ControlParents {
            workspace_owner: "other",
            ..valid
        },
        ControlParents {
            workspace_sandbox: "other",
            ..valid
        },
        ControlParents {
            sandbox: "other",
            ..valid
        },
        ControlParents {
            sandbox_owner: "other",
            ..valid
        },
    ] {
        assert!(!control_parent_links(IDENTITY, wrong));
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
