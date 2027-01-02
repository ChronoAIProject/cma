use std::cell::RefCell;

use cma_operation_runner::fenced_timeout::workspace_removal_terminal::workspace_terminal_victims;
use cma_sandbox_domain::status::WorktreeStatus;

#[test]
fn terminal_fold_keeps_both_tails_and_the_first_refusal() {
    let observed = RefCell::new(Vec::new());
    let settled = |id: &u8| {
        observed.borrow_mut().push(("agent", *id));
        *id != 3
    };
    let status = |id: &u8| {
        observed.borrow_mut().push(("worktree", *id));
        if *id == 6 {
            WorktreeStatus::Ready
        } else {
            WorktreeStatus::Removed
        }
    };
    assert!(workspace_terminal_victims(&[], &[], settled, status));
    assert!(workspace_terminal_victims(
        &[1, 2],
        &[4, 5],
        settled,
        status
    ));
    assert_eq!(
        *observed.borrow(),
        [("agent", 1), ("agent", 2), ("worktree", 4), ("worktree", 5)]
    );
    observed.borrow_mut().clear();
    assert!(!workspace_terminal_victims(
        &[1, 3, 2],
        &[4, 5],
        settled,
        status
    ));
    assert_eq!(*observed.borrow(), [("agent", 1), ("agent", 3)]);
    observed.borrow_mut().clear();
    assert!(!workspace_terminal_victims(
        &[1, 2],
        &[4, 5, 6, 7],
        settled,
        status
    ));
    assert_eq!(
        *observed.borrow(),
        [
            ("agent", 1),
            ("agent", 2),
            ("worktree", 4),
            ("worktree", 5),
            ("worktree", 6)
        ]
    );
}

use cma_operation_runner::fenced_timeout::workspace_removal_terminal::{
    memory_offline_children, memory_removal_agent_evidence, memory_removal_evidence,
    memory_removal_lease, memory_removal_roster, memory_removal_terminal_input,
    memory_retained_action, MemoryOfflineWorktree, MemoryRemovalEvidence, MemoryRemovalRoster,
    MemoryRetainedAction, MemoryRetainedObservation, ObservedRemovalAgent, ObservedRemovalWorktree,
    RemovalAgentLink, RemovalWorktreeLink,
};
use cma_operation_runner::removal::{RemovalChildScope, RemovalVictims};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[test]
fn claimed_roster_distinguishes_corruption_from_drift() {
    let scope = RemovalChildScope {
        workspace_id: "workspace",
        sandbox_id: "sandbox",
        owner: "owner",
    };
    let agent = ObservedRemovalAgent {
        id: "agent",
        scope,
        status: AgentStatus::Deleted,
        worktree: Some(RemovalAgentLink {
            workspace: "workspace",
            agent: Some("agent"),
        }),
    };
    let tree = ObservedRemovalWorktree {
        id: "worktree",
        scope,
        expects_agent: true,
        agent: Some(RemovalWorktreeLink {
            workspace: "workspace",
            worktree: "worktree",
        }),
    };
    let expected = RemovalVictims {
        agents: &["agent"],
        worktrees: &["worktree"],
    };
    let changed = RemovalVictims {
        agents: &["different"],
        worktrees: &["worktree"],
    };
    let empty = RemovalVictims {
        agents: &[],
        worktrees: &[],
    };
    assert_eq!(
        memory_removal_roster(scope, expected, &[agent], &[tree]),
        MemoryRemovalRoster::Matched
    );
    assert_eq!(
        memory_removal_roster(scope, changed, &[agent], &[tree]),
        MemoryRemovalRoster::Conflict
    );
    assert_eq!(
        memory_removal_roster(scope, empty, &[agent], &[tree]),
        MemoryRemovalRoster::Conflict
    );

    let unlinked = ObservedRemovalAgent {
        worktree: Some(RemovalAgentLink {
            workspace: "workspace",
            agent: Some("another"),
        }),
        ..agent
    };
    assert_eq!(
        memory_removal_roster(scope, expected, &[unlinked], &[tree]),
        MemoryRemovalRoster::Conflict
    );
    let live = ObservedRemovalAgent {
        status: AgentStatus::Ready,
        ..unlinked
    };
    assert_eq!(
        memory_removal_roster(scope, changed, &[live], &[tree]),
        MemoryRemovalRoster::Corrupt
    );
    let foreign = ObservedRemovalWorktree {
        scope: RemovalChildScope {
            owner: "different",
            ..scope
        },
        ..tree
    };
    assert_eq!(
        memory_removal_roster(scope, empty, &[agent], &[foreign]),
        MemoryRemovalRoster::Corrupt
    );
    let wrong_reverse = ObservedRemovalWorktree {
        agent: Some(RemovalWorktreeLink {
            workspace: "workspace",
            worktree: "different",
        }),
        ..tree
    };
    assert_eq!(
        memory_removal_roster(scope, expected, &[agent], &[wrong_reverse]),
        MemoryRemovalRoster::Conflict
    );
}

#[test]
fn roster_gate_requires_exact_terminal_evidence() {
    use MemoryRemovalEvidence as Verdict;
    use MemoryRemovalRoster as Roster;

    assert_eq!(
        memory_removal_evidence(Roster::Matched, None),
        Verdict::Read
    );
    assert_eq!(
        memory_removal_evidence(Roster::Matched, Some(false)),
        Verdict::Conflict
    );
    assert_eq!(
        memory_removal_evidence(Roster::Matched, Some(true)),
        Verdict::Accepted
    );
    assert_eq!(
        memory_removal_evidence(Roster::Conflict, Some(true)),
        Verdict::Conflict
    );
    assert_eq!(
        memory_removal_evidence(Roster::Corrupt, Some(true)),
        Verdict::Corrupt
    );
}

#[test]
fn terminal_evidence_follows_the_complete_validation() {
    assert_eq!(
        memory_removal_terminal_input(false),
        MemoryRemovalEvidence::Conflict
    );
    assert_eq!(
        memory_removal_terminal_input(true),
        MemoryRemovalEvidence::Read
    );
}

#[test]
fn validation_reads_only_the_deleted_agents() {
    use MemoryRemovalEvidence as Verdict;
    for (status, evidence, expected) in [
        (AgentStatus::Ready, None, Verdict::Accepted),
        (AgentStatus::Stopped, None, Verdict::Accepted),
        (AgentStatus::Deleted, None, Verdict::Read),
        (AgentStatus::Deleted, Some(false), Verdict::Conflict),
        (AgentStatus::Deleted, Some(true), Verdict::Accepted),
    ] {
        assert_eq!(memory_removal_agent_evidence(status, evidence), expected);
    }
}

#[test]
fn offline_roster_needs_the_last_worktree() {
    let removed = MemoryOfflineWorktree {
        status: WorktreeStatus::Removed,
        linked_agent: None,
    };
    let live = MemoryOfflineWorktree {
        status: WorktreeStatus::Ready,
        linked_agent: Some(AgentStatus::Stopped),
    };
    let deleted = MemoryOfflineWorktree {
        status: WorktreeStatus::Ready,
        linked_agent: Some(AgentStatus::Deleted),
    };
    let orphan = MemoryOfflineWorktree {
        linked_agent: None,
        ..live
    };
    assert!(memory_offline_children(&[removed, live]));
    assert!(!memory_offline_children(&[removed, live, deleted]));
    assert!(!memory_offline_children(&[removed, live, orphan]));
}

#[test]
fn retained_removal_reads_and_rechecks_in_order() {
    use MemoryRetainedAction as Action;
    use MemoryRetainedObservation as Seen;
    for (seen, action) in [
        (
            Seen::Parent {
                status: SandboxStatus::Paused,
                stopped: true,
            },
            Action::ReadOfflineChildren,
        ),
        (
            Seen::Parent {
                status: SandboxStatus::Paused,
                stopped: false,
            },
            Action::SkipOfflineChildren,
        ),
        (
            Seen::Parent {
                status: SandboxStatus::Retired,
                stopped: true,
            },
            Action::SkipOfflineChildren,
        ),
        (Seen::Initial { terminal: true }, Action::Recheck),
        (Seen::Initial { terminal: false }, Action::ReadChildren),
        (Seen::Child(AgentStatus::Deleted), Action::SkipChild),
        (Seen::Child(AgentStatus::Stopped), Action::SettleChild),
        (Seen::Rechecked(false), Action::Conflict),
        (Seen::Rechecked(true), Action::Publish),
    ] {
        assert_eq!(memory_retained_action(seen), action);
    }
}

#[test]
fn the_retained_removal_lease_requires_its_original_origin() {
    let admitted = ActiveOpLease::successor(
        None,
        "remove".into(),
        MajorOpKind::RemoveWorkspace,
        "original".into(),
        0,
    )
    .unwrap();
    let taken = admitted.take_over("replacement".into(), 1).unwrap();
    assert!(memory_removal_lease(true, &taken, admitted.op_fence));
    assert!(!memory_removal_lease(true, &taken, taken.op_fence));
    assert!(!memory_removal_lease(false, &taken, admitted.op_fence));
}
