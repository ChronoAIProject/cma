use cma_operation_runner::fenced_timeout::delete_agent_rules::terminal::{
    delete_worktree_publication, DeleteWorktreePublication,
};
use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    delete_claim_custody, delete_claim_path, delete_purge_action, delete_receiver_action,
    delete_receiver_budget_ms, DeleteClaimPath, DeleteClaimStore, DeleteCustodyAction,
    DeletePurgeAction, DeletePurgeReply, DeleteReceiverAction, DeleteReceiverObservation,
    DeleteReceiverTarget, DeleteRuntimeObservation,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorktreeStatus};

#[test]
fn delete_worker_checks_agent_before_exact_slot_and_phase() {
    use DeleteWorkerEntry::{Inspect, MismatchedProof, Superseded};
    use OpExecPhase::{Executing, FencingRollback};

    let scope = DeleteWorkerScope {
        owner: "owner-a",
        sandbox: "sandbox-a",
        workspace: "workspace-a",
        worktree: "worktree-a",
        status: AgentStatus::Deleting,
    };
    let agent = 7u64;
    let row = Some(DeleteWorkerAgent {
        agent: &agent,
        scope,
    });
    let slot = DeleteWorkerSlot {
        agent: "agent-a",
        fence: 12,
        runtime: "runtime-a",
        boot: "boot-a",
    };
    assert!(matches!(
        delete_worker_entry::<u64>(scope, None, "agent-a", 12, FencingRollback, None),
        Superseded
    ));
    for changed in [
        DeleteWorkerScope {
            owner: "owner-b",
            ..scope
        },
        DeleteWorkerScope {
            sandbox: "sandbox-b",
            ..scope
        },
        DeleteWorkerScope {
            workspace: "workspace-b",
            ..scope
        },
        DeleteWorkerScope {
            worktree: "worktree-b",
            ..scope
        },
        DeleteWorkerScope {
            status: AgentStatus::Deleted,
            ..scope
        },
    ] {
        let drift = Some(DeleteWorkerAgent {
            agent: &agent,
            scope: changed,
        });
        assert!(matches!(
            delete_worker_entry(scope, drift, "agent-a", 12, Executing, None),
            Superseded
        ));
    }
    assert!(matches!(
        delete_worker_entry(scope, row, "agent-b", 12, Executing, Some(slot)),
        MismatchedProof
    ));
    assert!(matches!(
        delete_worker_entry(scope, row, "agent-a", 13, Executing, Some(slot)),
        MismatchedProof
    ));
    assert!(matches!(
        delete_worker_entry(scope, row, "agent-a", 12, FencingRollback, Some(slot)),
        MismatchedProof
    ));
    assert!(matches!(
        delete_worker_entry(scope, row, "agent-a", 12, Executing, None),
        MismatchedProof
    ));
    assert!(matches!(
        delete_worker_entry(scope, row, "agent-a", 12, Executing, Some(slot)),
        Inspect { agent: accepted, slot: DeleteWorkerSlot { agent: "agent-a", fence: 12, runtime: "runtime-a", boot: "boot-a" } } if std::ptr::eq(accepted, &agent)
    ));
}

#[test]
fn terminal_worktree_publication_changes_the_tree_once() {
    use DeleteWorktreePublication::{AlreadyRemoved, Remove, RevisionExhausted};

    assert_eq!(
        delete_worktree_publication(WorktreeStatus::Removed, u64::MAX),
        AlreadyRemoved
    );
    for status in [
        WorktreeStatus::Creating,
        WorktreeStatus::Ready,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
    ] {
        assert_eq!(
            delete_worktree_publication(status, 7),
            Remove { revision: 8 }
        );
        assert_eq!(
            delete_worktree_publication(status, u64::MAX),
            RevisionExhausted
        );
    }
}

#[test]
fn paused_delete_takes_precedence_over_undispatched_delete() {
    use DeleteClaimPath::{Offline, Receiver, Undispatched};
    use SandboxStatus::{Active, Paused};

    assert_eq!(delete_claim_path(Paused, false, true), Offline);
    assert_eq!(delete_claim_path(Paused, false, false), Offline);
    assert_eq!(delete_claim_path(Paused, true, true), Undispatched);
    assert_eq!(delete_claim_path(Active, true, true), Undispatched);
    assert_eq!(delete_claim_path(Active, true, false), Receiver);
}

#[test]
fn delete_receiver_budget_closes_at_custody_equality() {
    let custody_until = 46_000;
    assert_eq!(
        delete_receiver_budget_ms(45_000, custody_until),
        Some(1_000)
    );
    assert_eq!(delete_receiver_budget_ms(45_999, custody_until), Some(1));
    assert_eq!(delete_receiver_budget_ms(46_000, custody_until), None);
    assert_eq!(delete_receiver_budget_ms(46_001, custody_until), None);
    assert_eq!(
        delete_receiver_budget_ms(i64::MIN, i64::MAX),
        Some(i64::MAX as u64),
    );
}

#[test]
fn changed_receiver_wins_over_a_paused_parent() {
    use DeleteReceiverAction::{AwaitingQuiescence, CheckCustody, Superseded};
    use SandboxStatus::{Active, Paused};

    let target = DeleteReceiverTarget {
        workspace: "workspace",
        checkout: "checkout",
        slot: "agent",
        runtime: "runtime",
        boot: "boot",
        generation: 2,
        home: "home",
    };
    let observed_runtime = DeleteRuntimeObservation {
        id: "runtime",
        boot: Some("boot"),
        generation: Some(2),
    };
    let active = DeleteReceiverObservation {
        workspace: "workspace",
        checkout: "checkout",
        slot: Some("agent"),
        runtime: Some(observed_runtime),
        home: Some("home"),
        parent: Active,
    };
    let paused = DeleteReceiverObservation {
        parent: Paused,
        ..active
    };
    assert_eq!(delete_receiver_action(target, active), CheckCustody);
    assert_eq!(delete_receiver_action(target, paused), AwaitingQuiescence);

    for moved in [
        DeleteReceiverObservation {
            workspace: "moved",
            ..paused
        },
        DeleteReceiverObservation {
            checkout: "moved",
            ..paused
        },
        DeleteReceiverObservation {
            slot: Some("other"),
            ..paused
        },
        DeleteReceiverObservation {
            runtime: None,
            ..paused
        },
        DeleteReceiverObservation {
            home: Some("moved"),
            ..paused
        },
    ] {
        assert_eq!(delete_receiver_action(target, moved), Superseded);
    }
    for runtime in [
        DeleteRuntimeObservation {
            id: "old",
            ..observed_runtime
        },
        DeleteRuntimeObservation {
            boot: Some("old"),
            ..observed_runtime
        },
        DeleteRuntimeObservation {
            generation: Some(1),
            ..observed_runtime
        },
    ] {
        let moved = DeleteReceiverObservation {
            runtime: Some(runtime),
            ..paused
        };
        assert_eq!(delete_receiver_action(target, moved), Superseded);
    }
}

#[test]
fn delete_custody_does_not_renew_at_expiry_and_keeps_the_origin() {
    use DeleteClaimStore::{Memory, Mongo};
    use DeleteCustodyAction::{Hold, Invalid, Reacquire, Renew, Start, TakeOver};

    let mut admitted = ActiveOpLease::successor(
        None,
        "delete-operation".into(),
        MajorOpKind::DeleteAgent,
        "unclaimed".into(),
        0,
    )
    .unwrap();
    admitted.lease_until_ms = 0;
    assert_eq!(
        delete_claim_custody(Mongo, &admitted.observe(), "older", 0, 5000),
        Start { expires_ms: 5000 }
    );
    admitted.lease_until_ms = 5000;
    assert_eq!(
        delete_claim_custody(Mongo, &admitted.observe(), "older", 0, 5000),
        Invalid
    );
    admitted.owner_member = "older".into();

    assert_eq!(
        delete_claim_custody(Mongo, &admitted.observe(), "older", 4999, 5000),
        Renew
    );
    assert_eq!(
        delete_claim_custody(Memory, &admitted.observe(), "older", 4999, 5000),
        Hold
    );
    assert_eq!(
        delete_claim_custody(Mongo, &admitted.observe(), "newer", 4999, 5000),
        Hold
    );
    assert_eq!(
        delete_claim_custody(Memory, &admitted.observe(), "older", 5000, 5000),
        Reacquire
    );

    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let mut original = admitted.clone();
        original.phase = phase;
        let key = original
            .effect_keys("agent")
            .supervisor_operation_key("purge_agent_slot");
        assert_eq!(
            delete_claim_custody(Mongo, &original.observe(), "newer", 5000, 5000),
            TakeOver
        );
        let newer = original.take_over("newer".into(), 5000).unwrap();
        assert_eq!(
            delete_claim_custody(Memory, &newer.observe(), "older", 10_000, 5000),
            TakeOver
        );
        let older = newer.take_over("older".into(), 10_000).unwrap();
        assert_eq!((newer.op_fence, older.op_fence), (2, 3));
        for attempt in [newer, older] {
            assert_eq!(attempt.op_id, "delete-operation");
            assert_eq!(attempt.originating_fence(), 1);
            assert_eq!(attempt.deadline_at_ms, 45_000);
            assert_eq!(attempt.phase, phase);
            assert_eq!(
                attempt
                    .effect_keys("agent")
                    .supervisor_operation_key("purge_agent_slot"),
                key
            );
        }
    }
}

#[test]
fn purge_requires_an_acknowledgement_to_settle() {
    use DeletePurgeAction as Action;
    use DeletePurgeReply as Reply;

    assert_eq!(
        delete_purge_action::<_, ()>(Reply::Acknowledged("receipt")),
        Action::Settle("receipt")
    );
    assert_eq!(
        delete_purge_action::<(), _>(Reply::Failed("unavailable")),
        Action::Retry("unavailable")
    );
    assert_eq!(
        delete_purge_action::<(), ()>(Reply::AttemptExpired),
        Action::AwaitingQuiescence
    );
    assert_eq!(
        delete_purge_action::<(), ()>(Reply::AccessRevoked),
        Action::Superseded
    );
    assert_eq!(
        delete_purge_action::<(), ()>(Reply::StaleFence),
        Action::StaleFence
    );
}
use cma_operation_runner::fenced_timeout::delete_agent_rules::entry::{
    delete_worker_entry, DeleteWorkerAgent, DeleteWorkerEntry, DeleteWorkerScope, DeleteWorkerSlot,
};
