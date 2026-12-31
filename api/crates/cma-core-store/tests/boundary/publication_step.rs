//! A worker publication ends exactly the numbered step that its Agent holds.
use cma_core_store::agent_worker_transaction::publication_step::{rules::*, *};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentWorkMutation, VersionedWorktree},
    Agent, AgentLogKind, AgentOrigin, AgentStatus, SandboxEventKind, Worktree, WorktreeStatus,
};
use mongodb::bson::{doc, Document};

pub(super) const APPENDED: &str = "2026-09-05T00:02:00Z";
const STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];
const KINDS: [MajorOpKind; 13] = [
    MajorOpKind::ClaimPreparedSandbox,
    MajorOpKind::ProvisionSandbox,
    MajorOpKind::CreateWorkspace,
    MajorOpKind::RemoveWorkspace,
    MajorOpKind::StartAgent,
    MajorOpKind::Turn,
    MajorOpKind::StopAgent,
    MajorOpKind::RestartAgent,
    MajorOpKind::DeleteAgent,
    MajorOpKind::PauseSandbox,
    MajorOpKind::ReviveSandbox,
    MajorOpKind::UpdateSandboxImage,
    MajorOpKind::RetireSandbox,
];

/// An Agent in this status that executes a numbered operation of this kind.
pub(super) fn numbered(status: AgentStatus, kind: MajorOpKind) -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = status;
    let lease = ActiveOpLease::successor(None, "operation".into(), kind, "worker".into(), 1_000);
    agent.hydrate_operation_lease(Some(lease.unwrap()));
    agent
}

/// The same without any effect on a runtime.
pub(super) fn untouched(status: AgentStatus, kind: MajorOpKind) -> Agent {
    let mut agent = numbered(status, kind);
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "creation".into(),
    };
    agent.ready_at = None;
    agent.conversation.runtime_generation = None;
    assert!(agent.has_no_runtime_effects());
    agent
}

/// The publication of this Agent by the holder of its operation.
pub(super) fn publication(current: &Agent, next: AgentStatus) -> AgentWorkMutation {
    let lease = current.operation_lease().unwrap();
    let mut agent = current.clone();
    agent.status = next;
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent,
        worktree: None,
        appended_at: APPENDED.into(),
        sandbox_event: None,
        agent_logs: vec![],
    }
}

pub(super) fn worktree(agent: &Agent, base_commit: &str) -> Worktree {
    Worktree {
        id: agent.worktree_id.clone(),
        agent_id: Some(agent.id.clone()),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: base_commit.into(),
        status: WorktreeStatus::Creating,
        revision: 4,
    }
}

/// Write this base commit over the Worktree of the revision 4.
pub(super) fn bind(mutation: &mut AgentWorkMutation, tree: &Worktree, base_commit: &str) {
    let mut worktree = tree.clone();
    worktree.base_commit = base_commit.into();
    mutation.worktree = Some(VersionedWorktree {
        expected_revision: 4,
        worktree,
    });
}

#[test]
fn a_publication_ends_only_its_own_step() {
    for held in KINDS {
        for asked in KINDS {
            let current = numbered(AgentStatus::Ready, held);
            let mutation = publication(&current, AgentStatus::Ready);
            let ends = numbered_publication(&current, &mutation, asked);
            assert_eq!(ends, held == asked, "{held:?} {asked:?}");
        }
    }
    let kind = MajorOpKind::StartAgent;
    let current = numbered(AgentStatus::Starting, kind);
    let own = publication(&current, AgentStatus::Ready);
    let ends = |current: &Agent, mutation: &AgentWorkMutation| {
        numbered_publication(current, mutation, kind)
    };
    let mut fence = own.clone();
    fence.fence += 1;
    assert!(!ends(&current, &fence));
    let mut holder = own.clone();
    holder.holder = "other".into();
    assert!(!ends(&current, &holder));
    let mut later = current.clone();
    later.hydrate_operation_fence(own.fence + 1);
    assert!(!ends(&later, &own));
    let mut free = current.clone();
    free.hydrate_operation_lease(None);
    assert!(!ends(&free, &own));
    let mut lease = current.operation_lease().unwrap().clone();
    lease.phase = OpExecPhase::FencingRollback;
    let mut ending = current.clone();
    ending.hydrate_operation_lease(Some(lease));
    assert!(!ends(&ending, &own));
}

#[test]
fn a_stop_ends_a_stopping_agent() {
    for current in STATUSES {
        for next in STATUSES {
            let step = (current, next) == (AgentStatus::Stopping, AgentStatus::Stopped);
            for numbered in [true, false] {
                assert_eq!(stop_published(current, next, numbered), step && numbered);
            }
            let agent = numbered(current, MajorOpKind::StopAgent);
            assert_eq!(publishes_stop(&agent, &publication(&agent, next)), step);
        }
    }
    let restart = numbered(AgentStatus::Stopping, MajorOpKind::RestartAgent);
    let mutation = publication(&restart, AgentStatus::Stopped);
    assert!(!publishes_stop(&restart, &mutation));
}

#[test]
fn a_workspace_is_bound_once() {
    let agent = numbered(AgentStatus::Starting, MajorOpKind::StartAgent);
    let binds = |agent: &Agent, stored: &str, revision, next: Option<&str>| {
        let mut tree = worktree(agent, stored);
        let mut mutation = publication(agent, AgentStatus::Starting);
        if let Some(next) = next {
            bind(&mut mutation, &tree, next);
        }
        tree.revision = revision;
        binds_workspace(agent, &tree, &mutation)
    };
    assert!(binds(&agent, "", 4, Some("commit")));
    assert!(!binds(&agent, "commit", 4, Some("commit")));
    assert!(!binds(&agent, "", 5, Some("commit")));
    assert!(!binds(&agent, "", 4, Some("")));
    assert!(!binds(&agent, "", 4, None));
    for status in STATUSES {
        let agent = numbered(status, MajorOpKind::StartAgent);
        let starts = status == AgentStatus::Starting;
        assert_eq!(binds(&agent, "", 4, Some("commit")), starts);
    }
    let restart = numbered(AgentStatus::Starting, MajorOpKind::RestartAgent);
    assert!(!binds(&restart, "", 4, Some("commit")));
}

#[test]
fn an_untouched_startup_waits_again() {
    let (starting, kind) = (AgentStatus::Starting, MajorOpKind::StartAgent);
    let agent = untouched(starting, kind);
    let waits = |agent: &Agent, change: fn(&mut AgentWorkMutation)| {
        let mut mutation = publication(agent, AgentStatus::Starting);
        mutation.agent.work.ready_at = APPENDED.into();
        change(&mut mutation);
        repeats_workspace_wait(agent, &mutation)
    };
    assert!(waits(&agent, |_| ()));
    let changes: [fn(&mut AgentWorkMutation); 6] = [
        |mutation| mutation.agent.work.ready_at = "2026-09-05T00:01:59Z".into(),
        |mutation| {
            let content = "note".into();
            mutation.agent_logs = vec![AgentLogKind::OwnerMessage { content }];
        },
        |mutation| {
            let tree = worktree(&mutation.agent, "");
            bind(mutation, &tree, "commit");
        },
        |mutation| mutation.sandbox_event = Some(SandboxEventKind::Created),
        |mutation| mutation.agent.status = AgentStatus::Failed,
        |mutation| mutation.fence += 1,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        assert!(!waits(&agent, change), "change {at}");
    }
    assert!(waits(&agent, |mutation| {
        mutation.agent.work.ready_at = "2026-09-05T00:09:00Z".into();
    }));
    assert!(!waits(&numbered(starting, kind), |_| ()));
    assert!(!waits(&untouched(AgentStatus::Ready, kind), |_| ()));
}

#[test]
fn an_effect_free_publication_needs_a_live_lease() {
    for bits in 0..16_u8 {
        let [starts, stops, untouched, same] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let expected = if untouched { starts } else { stops && same };
        assert_eq!(needs_live_lease(starts, stops, untouched, same), expected);
    }
    let live = doc! {"$gt": [
        {"$dateFromString": {
            "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
        }},
        "$$NOW",
    ]};
    let filter = |agent: &Agent, mutation: &AgentWorkMutation| -> Document {
        let mut filter = doc! {"_id": "agent"};
        fence_publication_only_work_lease(&mut filter, agent, mutation);
        filter
    };
    let fenced = doc! {"_id": "agent", "$expr": live};
    let open = doc! {"_id": "agent"};
    let start = untouched(AgentStatus::Starting, MajorOpKind::StartAgent);
    let mutation = publication(&start, AgentStatus::Starting);
    assert_eq!(filter(&start, &mutation), fenced);
    let started = numbered(AgentStatus::Starting, MajorOpKind::StartAgent);
    let mutation = publication(&started, AgentStatus::Ready);
    assert_eq!(filter(&started, &mutation), open);
    let stop = numbered(AgentStatus::Stopping, MajorOpKind::StopAgent);
    let mut mutation = publication(&stop, AgentStatus::Stopped);
    assert_eq!(filter(&stop, &mutation), fenced);
    // A Stop with the receipt of its effect does not depend on the end of the lease.
    let receipt = serde_json::json!([{
        "step": "close_process", "operation_id": "operation",
        "request_sha256": "a".repeat(64), "completed_at": APPENDED,
    }]);
    mutation.agent.work.receipts = serde_json::from_value(receipt).unwrap();
    assert_eq!(filter(&stop, &mutation), open);
}
