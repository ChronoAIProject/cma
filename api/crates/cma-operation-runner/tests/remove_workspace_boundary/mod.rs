use cma_operation_runner::fenced_timeout::remove_workspace_rules::*;
use cma_operation_runner::removal::RemovalChildScope;
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus},
};

#[test]
fn memory_physical_stop_requires_retained_pause_or_verified_retirement() {
    use std::cell::Cell;

    let lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    let parent = MemoryRemovalOfflineParent {
        status: SandboxStatus::Paused,
        has_runtime: false,
        has_in_flight_operation: false,
        has_reserved_runtime: false,
        has_capture: false,
        archive_pending: false,
        has_home_attachment: true,
        lease: Some(&lease),
        retired_at: None,
    };
    let reads = Cell::new(0);
    let validate = || {
        reads.set(reads.get() + 1);
        true
    };
    assert!(memory_removal_parent_stopped(
        MemoryRemovalOfflineParent { ..parent },
        validate
    ));
    for refused in [
        MemoryRemovalOfflineParent {
            has_runtime: true,
            ..parent
        },
        MemoryRemovalOfflineParent {
            has_in_flight_operation: true,
            ..parent
        },
        MemoryRemovalOfflineParent {
            has_reserved_runtime: true,
            ..parent
        },
        MemoryRemovalOfflineParent {
            has_capture: true,
            ..parent
        },
        MemoryRemovalOfflineParent {
            archive_pending: true,
            ..parent
        },
        MemoryRemovalOfflineParent {
            lease: None,
            ..parent
        },
        MemoryRemovalOfflineParent {
            has_home_attachment: false,
            ..parent
        },
        MemoryRemovalOfflineParent {
            status: SandboxStatus::Retired,
            ..parent
        },
    ] {
        assert!(!memory_removal_parent_stopped(refused, validate));
    }
    assert_eq!(reads.get(), 0);
    let retired = MemoryRemovalOfflineParent {
        status: SandboxStatus::Retired,
        retired_at: Some("time"),
        ..parent
    };
    assert!(memory_removal_parent_stopped(
        MemoryRemovalOfflineParent { ..retired },
        validate
    ));
    assert!(!memory_removal_parent_stopped(retired, || false));
    assert_eq!(reads.get(), 1);
}

#[test]
fn mongo_publication_entry_keeps_cutoff_and_identity() {
    let mut lease = ActiveOpLease::successor(
        None,
        "removal".into(),
        MajorOpKind::RemoveWorkspace,
        "worker".into(),
        0,
    )
    .unwrap();
    lease.deadline_at_ms = 100;
    let entry = |lease: &ActiveOpLease, now, owner| {
        removal_publication_entry(
            WorkspaceStatus::Removing,
            lease,
            now,
            "parent",
            "owner",
            "parent",
            owner,
        )
    };
    assert!(entry(&lease, 99, "owner"));
    assert!(!entry(&lease, 100, "owner"));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(entry(&lease, 101, "owner"));
    assert!(!entry(&lease, 101, "foreign"));
    assert!(!removal_publication_entry(
        WorkspaceStatus::Ready,
        &lease,
        101,
        "parent",
        "owner",
        "parent",
        "owner"
    ));
    assert!(!removal_publication_entry(
        WorkspaceStatus::Removing,
        &lease,
        101,
        "parent",
        "owner",
        "foreign",
        "owner"
    ));
    lease.op_kind = MajorOpKind::CreateWorkspace;
    assert!(!entry(&lease, 99, "owner"));
}

#[test]
fn mongo_publication_victims_require_both_exact_terminal_rosters() {
    use std::cell::Cell;

    let agents = [("agent", AgentStatus::Deleted)];
    let trees = [("tree", WorktreeStatus::Removed)];
    let reads = Cell::new(0);
    let admitted = || {
        reads.set(reads.get() + 1);
        Some((vec!["agent"], vec!["tree"]))
    };
    assert!(!removal_publication_victims(
        &[("agent", AgentStatus::Deleting)],
        &trees,
        admitted
    ));
    assert!(!removal_publication_victims(
        &agents,
        &[("tree", WorktreeStatus::Removing)],
        admitted
    ));
    assert_eq!(reads.get(), 0);
    assert!(!removal_publication_victims(&agents, &trees, || None));
    assert!(!removal_publication_victims(&agents, &trees, || Some((
        vec!["other-agent"],
        vec!["tree"]
    ))));
    assert!(!removal_publication_victims(&agents, &trees, || Some((
        vec!["agent"],
        vec!["other-tree"]
    ))));
    assert!(removal_publication_victims(&agents, &trees, admitted));
    assert_eq!(reads.get(), 1);
    assert!(removal_publication_victims(&[], &[], || Some((
        vec![],
        vec![]
    ))));
}

#[test]
fn reply_rejects_stale_and_changed_evidence() {
    let request = FencedRequest::<_, (), ()>::new(
        12,
        RemoveWorkspacePayloadWithSlots::<()> {
            rt_op_id: "original-removal-key".into(),
            workspace_id: "workspace".into(),
            name: "checkout".into(),
            agent_slots: vec![],
        },
    );
    for (fence, operation, workspace, expected) in [
        (
            12,
            "original-removal-key",
            "workspace",
            RemovalReplyAction::Publish,
        ),
        (
            11,
            "original-removal-key",
            "workspace",
            RemovalReplyAction::Conflict,
        ),
        (
            12,
            "another-removal-key",
            "workspace",
            RemovalReplyAction::Conflict,
        ),
        (
            12,
            "original-removal-key",
            "another-workspace",
            RemovalReplyAction::Conflict,
        ),
    ] {
        let reply = FencedReceipt::<_, ()>::new(
            fence,
            RemoveWorkspaceReceipt {
                rt_op_id: operation.into(),
                workspace_id: workspace.into(),
            },
        );
        assert_eq!(
            removal_reply::<_, &str>(
                request.request_identity(),
                RemovalReply::Receipt(reply.reply_evidence())
            ),
            expected
        );
    }
    assert_eq!(
        removal_reply::<_, &str>(request.request_identity(), RemovalReply::StaleFence),
        RemovalReplyAction::Conflict
    );
    assert_eq!(
        removal_reply(
            request.request_identity(),
            RemovalReply::Unavailable("lost reply")
        ),
        RemovalReplyAction::TryOffline("lost reply")
    );
}

#[test]
fn offline_is_only_for_the_owner_of_a_paused_or_retired_parent() {
    let parent = |status, owner| {
        Some(RemovalParent {
            status,
            owner,
            capturing: false,
            archive_pending: false,
        })
    };
    assert!(!removal_offline_eligible(None, "owner"));
    for status in [SandboxStatus::Paused, SandboxStatus::Retired] {
        assert!(removal_offline_eligible(parent(status, "owner"), "owner"));
        assert!(!removal_offline_eligible(
            parent(status, "foreign"),
            "owner"
        ));
    }
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Provisioning,
        SandboxStatus::Pausing,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
    ] {
        assert!(!removal_offline_eligible(parent(status, "owner"), "owner"));
    }
}

#[test]
fn authority_refusals_precede_status_refusals() {
    let paused = RemovalParent {
        status: SandboxStatus::Paused,
        owner: "owner",
        capturing: false,
        archive_pending: false,
    };
    let archived = RemovalParent {
        archive_pending: true,
        ..paused
    };
    assert_eq!(
        removal_parent_action(RemovalAuthority::Expired, archived, "owner"),
        RemovalParentAction::AuthorityExpired
    );
    assert_eq!(
        removal_parent_action(RemovalAuthority::ParentChanged, archived, "owner"),
        RemovalParentAction::ParentChanged
    );
    assert_eq!(
        removal_parent_action(RemovalAuthority::Current, archived, "owner"),
        RemovalParentAction::Conflict
    );
    assert_eq!(
        removal_parent_action(RemovalAuthority::Current, paused, "owner"),
        RemovalParentAction::OfflineChildrenPending
    );
    assert_eq!(
        removal_parent_action(RemovalAuthority::Current, paused, "foreign"),
        RemovalParentAction::ReadOperation
    );
    assert_eq!(
        removal_parent_action(
            RemovalAuthority::Current,
            RemovalParent {
                capturing: true,
                ..paused
            },
            "owner"
        ),
        RemovalParentAction::ReadOperation
    );
    assert_eq!(
        removal_parent_action(
            RemovalAuthority::Current,
            RemovalParent {
                status: SandboxStatus::Pausing,
                ..paused
            },
            "owner"
        ),
        RemovalParentAction::RuntimeUnavailable
    );
    assert_eq!(
        removal_parent_action(
            RemovalAuthority::Current,
            RemovalParent {
                status: SandboxStatus::Retired,
                ..paused
            },
            "owner"
        ),
        RemovalParentAction::Conflict
    );
}

#[test]
fn failed_early_budget_fences_before_any_child_work() {
    assert_eq!(
        removal_children_action::<u64>(OpExecPhase::Executing, None, SandboxStatus::Active),
        RemovalChildrenAction::Fence
    );
    assert_eq!(
        removal_children_action::<u64>(OpExecPhase::Executing, None, SandboxStatus::Paused),
        RemovalChildrenAction::Fence
    );
    assert_eq!(
        removal_children_action(OpExecPhase::Executing, Some(0), SandboxStatus::Active),
        RemovalChildrenAction::Advance
    );
    assert_eq!(
        removal_children_action::<u64>(OpExecPhase::FencingRollback, None, SandboxStatus::Active),
        RemovalChildrenAction::Advance
    );
    assert_eq!(
        removal_children_action::<u64>(OpExecPhase::FencingRollback, None, SandboxStatus::Retiring),
        RemovalChildrenAction::Wait
    );
}

#[test]
fn send_budget_is_reobserved_only_for_forward_work() {
    assert_eq!(
        removal_send_action(OpExecPhase::Executing, Some(29)),
        RemovalSend::Forward(29)
    );
    assert_eq!(
        removal_send_action(OpExecPhase::Executing, Some(0)),
        RemovalSend::Forward(0)
    );
    assert_eq!(
        removal_send_action::<u64>(OpExecPhase::Executing, None),
        RemovalSend::Fence
    );
    assert_eq!(
        removal_send_action(OpExecPhase::FencingRollback, Some(29)),
        RemovalSend::Probe(5)
    );
    assert_eq!(
        removal_send_action::<u64>(OpExecPhase::FencingRollback, None),
        RemovalSend::Probe(5)
    );
}

#[test]
fn request_requires_the_exact_status_and_kind() {
    assert!(removal_request_eligible(
        WorkspaceStatus::Removing,
        MajorOpKind::RemoveWorkspace
    ));
    assert!(!removal_request_eligible(
        WorkspaceStatus::Removing,
        MajorOpKind::CreateWorkspace
    ));
    assert!(!removal_request_eligible(
        WorkspaceStatus::Ready,
        MajorOpKind::RemoveWorkspace
    ));
}

#[test]
fn request_checks_provenance_before_collecting_children() {
    use std::cell::RefCell;

    let scope = RemovalChildScope {
        workspace_id: "workspace",
        sandbox_id: "sandbox",
        owner: "owner",
    };
    let calls = RefCell::new(Vec::new());
    let plan = |status, kind, provenance, children| {
        calls.borrow_mut().clear();
        plan_removal_request(
            status,
            kind,
            scope,
            || {
                calls.borrow_mut().push("provenance");
                provenance
            },
            || {
                calls.borrow_mut().push("children");
                children
            },
        )
    };
    let ineligible = plan(
        WorkspaceStatus::Ready,
        MajorOpKind::RemoveWorkspace,
        Err(67),
        vec![],
    );
    assert!(matches!(ineligible, Err(RemovalRequestError::Ineligible)));
    assert!(calls.borrow().is_empty());
    let wrong_kind = plan(
        WorkspaceStatus::Removing,
        MajorOpKind::CreateWorkspace,
        Ok(9),
        vec![],
    );
    assert!(matches!(wrong_kind, Err(RemovalRequestError::Ineligible)));
    assert!(calls.borrow().is_empty());
    let refused = plan(
        WorkspaceStatus::Removing,
        MajorOpKind::RemoveWorkspace,
        Err(67),
        vec![("bad", scope), ("bad", scope)],
    );
    assert!(matches!(refused, Err(RemovalRequestError::Provenance(67))));
    assert_eq!(*calls.borrow(), ["provenance"]);
    let refused_children = plan(
        WorkspaceStatus::Removing,
        MajorOpKind::RemoveWorkspace,
        Ok(9),
        vec![("bad", scope), ("bad", scope)],
    );
    assert!(matches!(
        refused_children,
        Err(RemovalRequestError::ChildInventory)
    ));
    assert_eq!(*calls.borrow(), ["provenance", "children"]);
    let (provenance, ordered) = plan(
        WorkspaceStatus::Removing,
        MajorOpKind::RemoveWorkspace,
        Ok(9),
        vec![("z", scope), ("a", scope)],
    )
    .unwrap();
    assert_eq!(provenance, 9);
    assert_eq!(
        ordered.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        ["a", "z"]
    );
    assert_eq!(*calls.borrow(), ["provenance", "children"]);
}

#[test]
fn inventory_checks_exact_scope_and_preserves_original_ids_in_byte_order() {
    let workspace = RemovalChildScope {
        workspace_id: "workspace",
        sandbox_id: "sandbox",
        owner: "owner",
    };
    let mut children = [
        ("é", workspace),
        ("agent-z", workspace),
        ("agent", workspace),
        ("agent-a", workspace),
    ];
    assert!(order_removal_children(workspace, &mut children));
    assert_eq!(
        children.map(|(id, _)| id),
        ["agent", "agent-a", "agent-z", "é"]
    );
    assert!(order_removal_children(workspace, &mut []));
    assert!(!order_removal_children(
        workspace,
        &mut [("agent", workspace), ("agent", workspace)]
    ));
    for foreign in [
        RemovalChildScope {
            workspace_id: "elsewhere",
            ..workspace
        },
        RemovalChildScope {
            sandbox_id: "elsewhere",
            ..workspace
        },
        RemovalChildScope {
            owner: "elsewhere",
            ..workspace
        },
    ] {
        assert!(!order_removal_children(
            workspace,
            &mut [("agent", workspace), ("foreign", foreign)]
        ));
    }
}

#[test]
fn pin_requires_the_exact_terminal_agent_set() {
    assert!(removal_pin_children(&[], &[], true));
    assert!(removal_pin_children(&["a", "b"], &["a", "b"], true));
    assert!(!removal_pin_children(&["a", "b"], &["a", "b"], false));
    assert!(!removal_pin_children(&["a", "b"], &["b", "a"], true));
    assert!(!removal_pin_children(&["a", "b"], &["a"], true));
    assert!(!removal_pin_children(&["a", "b"], &["a", "b", "b"], true));
}

mod recording;

#[test]
fn pin_replays_only_the_exact_target_and_first_pin_excludes_equality() {
    use cma_operation_runner::writer::PublicationTarget;
    let target = || PublicationTarget {
        runtime: "run",
        generation: 7,
        boot: "boot",
        home: "home",
    };
    let phase = OpExecPhase::Executing;
    let rollback = OpExecPhase::FencingRollback;
    assert!(removal_pin_target(phase, 99, 100, None, target()));
    assert!(!removal_pin_target(phase, 100, 100, None, target()));
    assert!(!removal_pin_target(rollback, 99, 100, None, target()));
    assert!(removal_pin_target(
        rollback,
        101,
        100,
        Some(target()),
        target()
    ));
    assert!(removal_pin_target(
        phase,
        100,
        100,
        Some(target()),
        target()
    ));
    for moved in [
        PublicationTarget {
            runtime: "other",
            ..target()
        },
        PublicationTarget {
            generation: 8,
            ..target()
        },
        PublicationTarget {
            boot: "other",
            ..target()
        },
        PublicationTarget {
            home: "other",
            ..target()
        },
    ] {
        assert!(!removal_pin_target(phase, 99, 100, Some(target()), moved));
    }
}

#[test]
fn publication_requires_terminal_children_and_the_applicable_deadline() {
    let kind = MajorOpKind::RemoveWorkspace;
    let phase = OpExecPhase::Executing;
    let rollback = OpExecPhase::FencingRollback;
    assert!(removal_publication_allowed(kind, phase, 99, 100, true));
    assert!(!removal_publication_allowed(kind, phase, 100, 100, true));
    assert!(removal_publication_allowed(kind, rollback, 101, 100, true));
    assert!(!removal_publication_allowed(
        kind, rollback, 101, 100, false
    ));
    assert!(!removal_publication_allowed(
        MajorOpKind::CreateWorkspace,
        phase,
        99,
        100,
        true
    ));
}

#[test]
fn fence_is_due_at_equality_only_for_executing() {
    assert!(!removal_fence_expired(OpExecPhase::Executing, 99, 100));
    assert!(removal_fence_expired(OpExecPhase::Executing, 100, 100));
    assert!(removal_fence_expired(OpExecPhase::Executing, 101, 100));
    assert!(!removal_fence_expired(
        OpExecPhase::FencingRollback,
        101,
        100
    ));
}

#[test]
fn pinned_takeover_retains_the_legacy_key_in_both_directions_and_phases() {
    use cma_operation_runner::writer::{
        authority, plan_removal, ClaimRequest, LeasePlan, ObservedCustody, RemovalSnapshot,
    };
    use cma_sandbox_domain::lease::ActiveOpLease;

    const WORKSPACE: &str = "workspace";
    let encoded_effect = |lease: &ActiveOpLease| {
        lease
            .effect_keys(WORKSPACE)
            .supervisor_operation_key("remove-workspace")
            .to_string()
    };

    for custody in [
        ObservedCustody::Memory,
        ObservedCustody::Mongo {
            binding_matches: Some(true),
            origin_key_present: false,
        },
    ] {
        let original = ActiveOpLease::successor(
            None,
            "workspace:workspace:remove:7".into(),
            MajorOpKind::RemoveWorkspace,
            "first".into(),
            0,
        )
        .unwrap();
        let select = |lease: &ActiveOpLease,
                      target_present,
                      valid_removal,
                      holder: &str,
                      now_ms| {
            plan_removal(
                RemovalSnapshot {
                    workspace_status: WorkspaceStatus::Removing,
                    lease,
                    custody,
                    target_present,
                    valid_removal,
                    successor_id: format!("workspace:workspace:remove-after:{}", lease.op_fence),
                },
                ClaimRequest {
                    holder: holder.into(),
                    now_ms,
                },
            )
        };
        assert!(matches!(
            select(&original, false, true, "second", 180_000),
            LeasePlan::Restart(_)
        ));
        assert!(matches!(
            select(&original, false, false, "second", 180_000),
            LeasePlan::Replace(_)
        ));

        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let mut prior = original.clone();
            prior.phase = phase;
            let key = encoded_effect(&prior);
            for (new_member, now_ms, fence) in [("second", 180_000, 2), ("first", 190_000, 3)] {
                // The durable lease is the compatibility boundary between executions.
                let stored = serde_json::to_vec(&prior).unwrap();
                let reread = serde_json::from_slice(&stored).unwrap();
                let LeasePlan::Replace(claimed) = select(&reread, true, true, new_member, now_ms)
                else {
                    panic!("a pinned target must transfer its existing claim");
                };
                assert_eq!(claimed.op_fence, fence);
                assert_eq!(claimed.originating_fence(), 1);
                assert_eq!(claimed.deadline_at_ms, 180_000);
                assert_eq!(claimed.op_id, "workspace:workspace:remove:7");
                assert_eq!(claimed.owner_member, new_member);
                assert_eq!(claimed.phase, phase);
                assert_eq!(encoded_effect(&claimed), key);
                assert!(!authority(&claimed, &prior, 1));
                assert!(authority(&claimed, &claimed, 1));
                prior = claimed;
            }
        }
    }
}

#[test]
fn samples_are_only_for_executing() {
    assert!(removal_samples_forward_budget(OpExecPhase::Executing));
    assert!(!removal_samples_forward_budget(
        OpExecPhase::FencingRollback
    ));
}

#[test]
fn missing_children_and_owner_have_distinct_waits() {
    assert_eq!(
        removal_pre_pin(RemovalPrePin::Children(Some("victims"))),
        RemovalPrePinAction::Proceed("victims")
    );
    assert_eq!(
        removal_pre_pin(RemovalPrePin::Owner(Some("receiver"))),
        RemovalPrePinAction::Proceed("receiver")
    );
    assert_eq!(
        removal_pre_pin(RemovalPrePin::<&str>::Children(None)),
        RemovalPrePinAction::RescheduleChildren
    );
    assert_eq!(
        removal_pre_pin(RemovalPrePin::<&str>::Owner(None)),
        RemovalPrePinAction::RetryOwner
    );
}

#[test]
fn offline_completion_requires_terminal_store_answer() {
    assert!(removal_offline_completion(Some(true)));
    assert!(!removal_offline_completion(Some(false)));
    assert!(!removal_offline_completion(None));
}

#[test]
fn unavailable_preserves_the_original_error_until_offline_completion() {
    assert_eq!(
        removal_after_unavailable(Some(true), "lost reply"),
        RemovalUnavailability::Settled
    );
    assert_eq!(
        removal_after_unavailable(Some(false), "lost reply"),
        RemovalUnavailability::Retry("lost reply")
    );
    assert_eq!(
        removal_after_unavailable(None, "lost reply"),
        RemovalUnavailability::Retry("lost reply")
    );
}

#[test]
fn memory_terminal_child_keeps_the_worktree_log_and_numbered_witness_bound() {
    use cma_operation_runner::removal::ChildDeleteState;
    use cma_sandbox_domain::lease::ActiveOpLease;

    let scope = RemovalChildScope {
        workspace_id: "workspace",
        sandbox_id: "sandbox",
        owner: "owner",
    };
    let agent = MemoryRemovalAgent {
        id: "agent",
        scope,
        revision: 9,
        fence: 1,
        terminal_seq: 11,
        deleted_at: Some("time"),
        settled: ChildDeleteState {
            deleted: true,
            has_operation: false,
            has_requested_stop: false,
            has_active_turn: false,
            work_settled: true,
        },
    };
    let tree = MemoryRemovalWorktree {
        id: "tree",
        scope,
        agent: Some("agent"),
        revision: 8,
        removed: true,
    };
    let log = MemoryRemovalLog {
        agent: "agent",
        seq: 11,
        appended_at: "time",
        deleted: true,
    };
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    let numbered = |agent_revision, worktree, worktree_revision, terminal_seq| {
        MemoryRemovalWitness::Numbered {
            lease: &lease,
            agent_revision,
            worktree,
            worktree_revision,
            terminal_seq,
        }
    };
    let check_numbered = |tree, log, witness| {
        memory_removal_child_terminal(MemoryRemovalAgent { ..agent }, tree, log, witness)
    };
    assert!(check_numbered(
        Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { ..log }),
        numbered(9, "tree", 8, 11)
    ));
    assert!(!check_numbered(
        None,
        Some(MemoryRemovalLog { ..log }),
        numbered(9, "tree", 8, 11)
    ));
    assert!(!check_numbered(
        Some(MemoryRemovalWorktree { ..tree }),
        None,
        numbered(9, "tree", 8, 11)
    ));
    assert!(!check_numbered(
        Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { seq: 12, ..log }),
        numbered(9, "tree", 8, 11)
    ));
    for witness in [
        numbered(7, "tree", 8, 11),
        numbered(9, "other", 8, 11),
        numbered(9, "tree", 7, 11),
        numbered(9, "tree", 8, 12),
    ] {
        assert!(!check_numbered(
            Some(MemoryRemovalWorktree { ..tree }),
            Some(MemoryRemovalLog { ..log }),
            witness
        ));
    }
    assert!(memory_removal_child_terminal(
        MemoryRemovalAgent { fence: 0, ..agent },
        Some(MemoryRemovalWorktree { ..tree }),
        Some(MemoryRemovalLog { ..log }),
        MemoryRemovalWitness::Historical {
            parsed_deleted_at: Some(1)
        }
    ));
    assert!(!memory_removal_child_terminal(
        agent,
        Some(tree),
        Some(log),
        MemoryRemovalWitness::Historical {
            parsed_deleted_at: Some(1)
        }
    ));
}

#[test]
fn failed_authority_read_is_distinct_from_changed_and_current_parent() {
    assert_eq!(
        removal_authority_observation(Err("expired")),
        RemovalAuthority::Expired
    );
    assert_eq!(
        removal_authority_observation::<&str>(Ok(true)),
        RemovalAuthority::ParentChanged
    );
    assert_eq!(
        removal_authority_observation::<&str>(Ok(false)),
        RemovalAuthority::Current
    );
}

#[test]
fn memory_cascade_requires_current_parent_and_applicable_phase() {
    let observed = MemoryRemovalCascade {
        status: SandboxStatus::Active,
        sandbox: "sandbox",
        owner: "owner",
        workspace_sandbox: "sandbox",
        workspace_owner: "owner",
        capturing: false,
        parent_unchanged: true,
        phase: OpExecPhase::Executing,
        kind: MajorOpKind::RemoveWorkspace,
        now_ms: 99,
        deadline_ms: 100,
        target_present: false,
    };
    assert!(memory_removal_may_advance(MemoryRemovalCascade {
        ..observed
    }));
    assert!(!memory_removal_may_advance(MemoryRemovalCascade {
        now_ms: 100,
        ..observed
    }));
    assert!(!memory_removal_may_advance(MemoryRemovalCascade {
        phase: OpExecPhase::FencingRollback,
        ..observed
    }));
    assert!(memory_removal_may_advance(MemoryRemovalCascade {
        phase: OpExecPhase::FencingRollback,
        target_present: true,
        now_ms: 100,
        ..observed
    }));
    assert!(!memory_removal_may_advance(MemoryRemovalCascade {
        capturing: true,
        ..observed
    }));
    assert!(!memory_removal_may_advance(MemoryRemovalCascade {
        parent_unchanged: false,
        ..observed
    }));
    assert!(!memory_removal_may_advance(MemoryRemovalCascade {
        workspace_owner: "foreign",
        ..observed
    }));
}

#[test]
fn memory_offline_retirement_and_pause_keep_distinct_finality() {
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Retired,
            OpExecPhase::FencingRollback,
            true,
            true,
            false
        ),
        MemoryRemovalOffline::FinishRetired
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Retired,
            OpExecPhase::Executing,
            true,
            false,
            true
        ),
        MemoryRemovalOffline::Refuse
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Retired,
            OpExecPhase::Executing,
            false,
            true,
            true
        ),
        MemoryRemovalOffline::Refuse
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Paused,
            OpExecPhase::Executing,
            true,
            false,
            true
        ),
        MemoryRemovalOffline::SettleRetained
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Paused,
            OpExecPhase::FencingRollback,
            true,
            false,
            true
        ),
        MemoryRemovalOffline::Wait
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Paused,
            OpExecPhase::FencingRollback,
            true,
            true,
            true
        ),
        MemoryRemovalOffline::SettleRetained
    );
    assert_eq!(
        memory_removal_offline(
            SandboxStatus::Paused,
            OpExecPhase::Executing,
            true,
            true,
            false
        ),
        MemoryRemovalOffline::Wait
    );
}
