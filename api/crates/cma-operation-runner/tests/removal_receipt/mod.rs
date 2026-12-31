use cma_operation_runner::removal::{
    classify_removal_reply, offline_removal_allowed, removal_cascade, removal_child_belongs,
    removal_child_is_settled, removal_child_slots, removal_finality_budget_ms,
    removal_parent_action, removal_receipt_matches, removal_request_allowed, removal_victims_match,
    ChildDeleteState, RemovalCascade, RemovalChild, RemovalChildScope, RemovalParentAction,
    RemovalPublication, RemovalSendFailure, RemovalVictims,
};
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn removal_request_requires_removing_and_the_removal_lease() {
    use MajorOpKind::{CreateWorkspace, RemoveWorkspace};
    use WorkspaceStatus::*;

    assert!(removal_request_allowed(Removing, RemoveWorkspace));
    assert!(!removal_request_allowed(Removing, CreateWorkspace));
    for status in [Preparing, Ready, Failed, Removed] {
        assert!(!removal_request_allowed(status, RemoveWorkspace));
    }
}

#[test]
fn offline_removal_requires_a_paused_or_retired_parent_and_matching_owner() {
    use SandboxStatus::*;

    for status in [Paused, Retired] {
        assert!(offline_removal_allowed(status, "owner", "owner"));
        assert!(!offline_removal_allowed(status, "owner", "other"));
    }
    for status in [
        Provisioning,
        Active,
        Pausing,
        Reviving,
        Rotating,
        Retiring,
        Failed,
    ] {
        assert!(!offline_removal_allowed(status, "owner", "owner"));
    }
}

#[test]
fn parent_routing_preserves_wait_and_conflict() {
    use RemovalParentAction::*;
    use SandboxStatus::*;

    for (status, owner, checkpoint, archive, expected) in [
        (Paused, "owner", false, None, RetryPaused),
        (Paused, "owner", false, Some(true), RetryPaused),
        (Paused, "owner", false, Some(false), Conflict),
        (Paused, "foreign", false, None, WaitForChildren),
        (Paused, "owner", true, None, WaitForChildren),
        (Pausing, "owner", false, None, RetryPausing),
        (Pausing, "owner", false, Some(false), Conflict),
        (Pausing, "foreign", false, None, WaitForChildren),
        (Pausing, "owner", true, None, WaitForChildren),
        (Retired, "owner", false, Some(true), Conflict),
        (Retired, "foreign", true, None, Conflict),
        (Active, "owner", false, None, AdvanceChildren),
        (Active, "foreign", true, None, AdvanceChildren),
        (Active, "owner", true, Some(false), Conflict),
        (Rotating, "owner", false, None, WaitForChildren),
        (Retiring, "owner", false, Some(true), WaitForChildren),
    ] {
        assert_eq!(
            removal_parent_action(status, owner, "owner", checkpoint, archive),
            expected,
        );
    }
}

#[test]
fn requires_the_exact_removal_receipt_identity() {
    let request = FencedRequest::<_, (), ()>::new(
        19,
        RemoveWorkspacePayloadWithSlots::<()> {
            rt_op_id: "fixture-operation".into(),
            workspace_id: "fixture-workspace".into(),
            name: "checkout".into(),
            agent_slots: Vec::new(),
        },
    );
    for (fence, operation, workspace, matches) in [
        (19, "fixture-operation", "fixture-workspace", true),
        (18, "fixture-operation", "fixture-workspace", false),
        (19, "another-operation", "fixture-workspace", false),
        (19, "fixture-operation", "another-workspace", false),
    ] {
        let response = FencedReceipt::<_, ()>::new(
            fence,
            RemoveWorkspaceReceipt {
                rt_op_id: operation.into(),
                workspace_id: workspace.into(),
            },
        );
        assert_eq!(
            removal_receipt_matches(request.request_identity(), response.reply_evidence()),
            matches
        );
    }
}

#[test]
fn removal_finality_probe_is_reserved_for_rollback() {
    assert_eq!(removal_finality_budget_ms(OpExecPhase::Executing), None);
    assert_eq!(
        removal_finality_budget_ms(OpExecPhase::FencingRollback),
        Some(5_000)
    );
}

#[test]
fn removal_reply_selects_only_matching_publication_or_the_exact_offline_error() {
    let request = FencedRequest::<_, (), ()>::new(
        19,
        RemoveWorkspacePayloadWithSlots::<()> {
            rt_op_id: "operation".into(),
            workspace_id: "workspace".into(),
            name: "checkout".into(),
            agent_slots: Vec::new(),
        },
    );
    for (fence, operation, workspace, expected) in [
        (19, "operation", "workspace", RemovalPublication::Publish),
        (18, "operation", "workspace", RemovalPublication::Conflict),
        (19, "foreign", "workspace", RemovalPublication::Conflict),
        (19, "operation", "foreign", RemovalPublication::Conflict),
    ] {
        let receipt = FencedReceipt::<_, ()>::new(
            fence,
            RemoveWorkspaceReceipt {
                rt_op_id: operation.into(),
                workspace_id: workspace.into(),
            },
        );
        let decision = classify_removal_reply::<_, u64>(
            request.request_identity(),
            Ok(receipt.reply_evidence()),
        );
        assert_eq!(decision, expected);
    }
    assert_eq!(
        classify_removal_reply::<_, u64>(
            request.request_identity(),
            Err(RemovalSendFailure::StaleFence)
        ),
        RemovalPublication::Conflict,
    );
    assert_eq!(
        classify_removal_reply(
            request.request_identity(),
            Err(RemovalSendFailure::Unavailable(73_u64))
        ),
        RemovalPublication::TryOffline(73),
    );
}

#[test]
fn child_inventory_returns_every_exact_slot_once() {
    let scope = RemovalChildScope {
        workspace_id: "workspace",
        sandbox_id: "sandbox",
        owner: "owner",
    };
    let child = |id| RemovalChild { id, scope };
    let children = [child("é"), child("a-b"), child("a"), child("z"), child("α")];

    assert_eq!(
        removal_child_slots(scope, &children, &[2, 1, 3, 0, 4]),
        Some(vec!["a", "a-b", "z", "é", "α"])
    );
    assert_eq!(removal_child_slots(scope, &[], &[]), Some(Vec::new()));
    assert_eq!(
        removal_child_slots(scope, &[child("")], &[0]),
        Some(vec![""])
    );
    assert_eq!(
        removal_child_slots(scope, &children, &[1, 2, 3, 0, 4]),
        None
    );
    assert_eq!(removal_child_slots(scope, &children, &[2, 1, 3, 0]), None);
    assert_eq!(
        removal_child_slots(scope, &children, &[2, 1, 3, 0, 0]),
        None
    );
    assert_eq!(
        removal_child_slots(scope, &children, &[2, 1, 3, 0, usize::MAX]),
        None
    );
    assert_eq!(
        removal_child_slots(scope, &[child("same"), child("same")], &[0, 1]),
        None
    );
    for foreign in [
        RemovalChildScope {
            workspace_id: "other",
            ..scope
        },
        RemovalChildScope {
            sandbox_id: "other",
            ..scope
        },
        RemovalChildScope {
            owner: "other",
            ..scope
        },
    ] {
        assert_eq!(
            removal_child_slots(
                scope,
                &[
                    child("a"),
                    RemovalChild {
                        id: "b",
                        scope: foreign
                    }
                ],
                &[0, 1]
            ),
            None,
        );
    }
}

#[test]
fn qualifies_the_exact_child_scope() {
    let workspace = RemovalChildScope {
        workspace_id: "workspace-1",
        sandbox_id: "sandbox-1",
        owner: "owner-1",
    };
    assert!(removal_child_belongs(workspace, workspace));
    for foreign in [
        RemovalChildScope {
            workspace_id: "workspace-2",
            ..workspace
        },
        RemovalChildScope {
            sandbox_id: "sandbox-2",
            ..workspace
        },
        RemovalChildScope {
            owner: "owner-2",
            ..workspace
        },
    ] {
        assert!(!removal_child_belongs(workspace, foreign));
    }
}

#[test]
fn rejects_each_pending_child_obligation() {
    let terminal = ChildDeleteState {
        deleted: true,
        has_operation: false,
        has_requested_stop: false,
        has_active_turn: false,
        work_settled: true,
    };
    assert!(removal_child_is_settled(terminal));
    for pending in [
        ChildDeleteState {
            deleted: false,
            ..terminal
        },
        ChildDeleteState {
            has_operation: true,
            ..terminal
        },
        ChildDeleteState {
            has_requested_stop: true,
            ..terminal
        },
        ChildDeleteState {
            has_active_turn: true,
            ..terminal
        },
        ChildDeleteState {
            work_settled: false,
            ..terminal
        },
    ] {
        assert!(!removal_child_is_settled(pending));
    }
}

#[test]
fn matches_exact_ordered_victim_sequences() {
    let admitted = RemovalVictims {
        agents: &["agent-1", "agent-2"],
        worktrees: &["tree-1", "tree-2"],
    };
    assert!(removal_victims_match(admitted, admitted));
    for changed in [
        RemovalVictims {
            agents: &["agent-2", "agent-1"],
            ..admitted
        },
        RemovalVictims {
            agents: &["agent-1"],
            ..admitted
        },
        RemovalVictims {
            worktrees: &["tree-1", "tree-3"],
            ..admitted
        },
        RemovalVictims {
            worktrees: &["tree-1", "tree-2", "tree-2"],
            ..admitted
        },
        RemovalVictims {
            agents: admitted.worktrees,
            worktrees: admitted.agents,
        },
    ] {
        assert!(!removal_victims_match(admitted, changed));
    }
}

#[test]
fn removal_cascade_preserves_refusal_and_rollback_order() {
    assert_eq!(removal_cascade(false, true, true), RemovalCascade::Refuse);
    assert_eq!(removal_cascade(true, true, true), RemovalCascade::Terminal);
    assert_eq!(
        removal_cascade(true, false, true),
        RemovalCascade::WaitForFinality
    );
    assert_eq!(
        removal_cascade(true, false, false),
        RemovalCascade::StageChildControls
    );
}
