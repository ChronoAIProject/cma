use super::{
    agent_startup_application::startup_end,
    agent_startup_projection::{expected, steps, StartedStore, AT, SETTLED},
    agent_startup_reservation::reserving,
    command_row_authority::command,
    scripted_server::{accepted, found, matched, server, Commands},
};
use cma_core_store::{
    agent_log_segments::{
        startup_failure::parent::{bootstrap_failure, fail_bootstrap, rules::*},
        transaction_scope::TransactionScope,
    },
    sandbox_storage::agent_records::agent_document,
    sandbox_transactions::ApplyError,
    worktrees::worktree_document,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind},
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
    OpExecPhase,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentOrigin, FirstMessageRecord, Sandbox,
    SandboxOrigin, Workspace, Worktree,
};
use mongodb::bson::{doc, serialize_to_bson, Document};

const CREATE: &str = "create-test";

/// A failed Sandbox with the Agent that its lifecycle Create reserved.
struct Create {
    parent: Sandbox,
    workspace: Workspace,
    tree: Worktree,
    agent: Agent,
    entries: Vec<AgentLogEntry>,
}

fn create() -> Create {
    let start = reserving();
    let (mut parent, mut tree, mut agent) =
        (start.claim.sandbox, start.claim.worktree, start.claim.agent);
    parent.status = SandboxStatus::Failed;
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: CREATE.into(),
    };
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: CREATE.into(),
    };
    tree.base_commit.clear();
    let kind = MajorOpKind::StartAgent;
    let lease = ActiveOpLease::successor(None, CREATE.into(), kind, "unclaimed".into(), 1000);
    agent.hydrate_operation_lease(Some(lease.unwrap()));
    Create {
        parent,
        workspace: start.claim.workspace,
        tree,
        agent,
        entries: vec![start.created],
    }
}

fn message(agent: &mut Agent) {
    let first = FirstMessageRecord::new(&agent.creation_key, "Inspect", AT);
    agent.conversation.first_message = Some(first.unwrap());
}

impl Create {
    fn row(&self) -> Document {
        let mut row = agent_document(&self.agent).unwrap();
        if let Some(lease) = self.agent.operation_lease() {
            row.insert("op_lease", serialize_to_bson(lease).unwrap());
        }
        row
    }

    /// End the Agent of this Create on a server that holds these two rows.
    async fn end(
        &self,
        row: Option<Document>,
        tree: Option<Document>,
        workspace: Option<&Workspace>,
        change: impl FnOnce(&mut StartedStore),
    ) -> (Result<(), ApplyError>, Commands, Vec<&'static str>) {
        let (client, commands) = server(move |name, command| {
            let on = command.get_str(name).unwrap_or_default();
            match (name, on) {
                ("find", "agents") => found(row.clone()),
                ("find", "worktrees") => found(tree.clone()),
                ("find", _) => found(None),
                ("update", _) => matched(1),
                ("insert", _) => doc! {"ok": 1, "n": 1},
                _ => accepted(),
            }
        })
        .await;
        let mut store = StartedStore::on(client);
        store.entries.clone_from(&self.entries);
        change(&mut store);
        let mut session = store.base.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let (end, parent) = (startup_end(), &self.parent);
        let ended = fail_bootstrap(
            store.logs(),
            &end,
            &mut scope,
            parent,
            workspace,
            CREATE,
            AT,
        )
        .await;
        (ended, commands, store.base.effects())
    }
}

fn conflict(ended: &Result<(), ApplyError>) -> bool {
    matches!(ended, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

#[tokio::test]
async fn a_create_ends_only_its_own_unopened_agent() {
    let place = Place {
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
    };
    let own = Created {
        place,
        operation: Some(CREATE),
    };
    let row = AgentRow {
        status: AgentStatus::Starting,
        never_opened: true,
        receiver: false,
        runtime: false,
        stop_requested: false,
        work_leased: false,
        operating: true,
        message_open: true,
    };
    assert_eq!(bootstrap_step(own, own, row), BootstrapStep::Fail);
    let unnamed = Created {
        operation: None,
        ..own
    };
    assert_eq!(bootstrap_step(unnamed, unnamed, row), BootstrapStep::Refuse);
    let other = |change: fn(&mut Created<'static>)| {
        let mut created = own;
        change(&mut created);
        created
    };
    for created in [
        unnamed,
        other(|created| created.operation = Some("other")),
        other(|created| created.place.owner = "other"),
        other(|created| created.place.sandbox = "other"),
        other(|created| created.place.workspace = "other"),
    ] {
        assert_eq!(bootstrap_step(own, created, row), BootstrapStep::Refuse);
    }
    let changes: [fn(&mut AgentRow); 6] = [
        |row| row.never_opened = false,
        |row| row.receiver = true,
        |row| row.runtime = true,
        |row| row.stop_requested = true,
        |row| row.work_leased = true,
        |row| row.operating = false,
    ];
    for change in changes {
        let mut changed = row;
        change(&mut changed);
        assert_eq!(bootstrap_step(own, own, changed), BootstrapStep::Refuse);
    }
    let ended = AgentRow {
        operating: false,
        message_open: false,
        ..row
    };
    for status in [
        AgentStatus::Stopped,
        AgentStatus::Deleted,
        AgentStatus::Failed,
    ] {
        let row = AgentRow { status, ..ended };
        assert_eq!(bootstrap_step(own, own, row), BootstrapStep::Settled);
        let operating = AgentRow {
            operating: true,
            ..row
        };
        let waiting = AgentRow {
            message_open: true,
            ..row
        };
        for refused in [operating, waiting] {
            assert_eq!(bootstrap_step(own, own, refused), BootstrapStep::Refuse);
        }
    }
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
    ] {
        let row = AgentRow { status, ..ended };
        assert_eq!(bootstrap_step(own, own, row), BootstrapStep::Refuse);
    }

    // A Create without an Agent has nothing to end. Its Workspace may be absent then.
    let start = create();
    let (ended, commands, effects) = start.end(None, None, None, |_| ()).await;
    ended.unwrap();
    assert_eq!(steps(&commands), expected(&[("find", "agents")]));
    assert!(effects.is_empty());
    // An Agent below a missing Workspace, one of another Create and one with a receiver or a runtime are refused.
    let mut foreign = create();
    foreign.agent.origin = AgentOrigin::Lifecycle {
        operation_id: "other".into(),
    };
    let mut received = start.row();
    received.insert("startup_receiver_epoch", 4_i64);
    let mut attached = start.row();
    attached.insert("runtime_attachment", doc! {});
    let workspace = Some(&start.workspace);
    for (row, workspace) in [
        (start.row(), None),
        (foreign.row(), workspace),
        (received, workspace),
        (attached, workspace),
    ] {
        let (ended, commands, _) = start.end(Some(row), None, workspace, |_| ()).await;
        assert!(conflict(&ended));
        assert_eq!(steps(&commands), expected(&[("find", "agents")]));
    }
    // An earlier end is accepted without another write.
    let mut settled = create();
    settled.agent.status = AgentStatus::Stopped;
    settled.agent.hydrate_operation_lease(None);
    let row = Some(settled.row());
    let (ended, commands, _) = settled.end(row, None, workspace, |_| ()).await;
    ended.unwrap();
    assert_eq!(steps(&commands), expected(&[("find", "agents")]));
}

#[test]
fn a_failed_create_ends_its_unclaimed_agent() {
    let start = create();
    let end = |change: fn(&mut Create)| {
        let mut changed = create();
        change(&mut changed);
        bootstrap_failure(
            &changed.parent,
            &changed.workspace,
            &changed.agent,
            &changed.tree,
            AT,
        )
    };
    let failed = end(|start| message(&mut start.agent)).unwrap();
    assert_eq!(failed.agent.status, AgentStatus::Failed);
    assert_eq!(failed.agent.failure.unwrap().class, "agent_parent_failed");
    assert!(failed
        .agent
        .conversation
        .first_message
        .unwrap()
        .is_terminal());
    assert_eq!(failed.worktree.status, WorktreeStatus::Failed);
    assert_eq!(failed.log.seq, start.agent.conversation.last_seq + 1);

    let changes: [(&str, fn(&mut Create)); 20] = [
        ("an active parent", |c| {
            c.parent.status = SandboxStatus::Active
        }),
        ("a manual parent", |c| {
            c.parent.origin = SandboxOrigin::Manual
        }),
        ("a manual Agent", |c| c.agent.origin = AgentOrigin::Manual),
        ("another owner", |c| c.parent.owner.0 = "other".into()),
        ("another Sandbox", |c| c.parent.id.0 = "other".into()),
        ("another Workspace", |c| c.workspace.id.0 = "other".into()),
        ("a ready Agent", |c| c.agent.status = AgentStatus::Ready),
        ("an opened runtime", |c| {
            c.agent.conversation.conversation_id = Some("conversation".into())
        }),
        ("no operation", |c| c.agent.hydrate_operation_lease(None)),
        ("another operation", |c| {
            lease(c, |lease| lease.op_id = "other".into())
        }),
        ("another kind", |c| {
            lease(c, |lease| lease.op_kind = MajorOpKind::StopAgent)
        }),
        ("a claimed operation", |c| {
            lease(c, |lease| lease.owner_member = "member".into())
        }),
        ("a second fence", |c| lease(c, |lease| lease.op_fence = 2)),
        ("a rollback", |c| {
            lease(c, |lease| lease.phase = OpExecPhase::FencingRollback)
        }),
        ("another Worktree", |c| c.tree.id.0 = "other".into()),
        ("a Worktree without an Agent", |c| c.tree.agent_id = None),
        ("a ready Worktree", |c| {
            c.tree.status = WorktreeStatus::Ready
        }),
        ("a Worktree with a commit", |c| {
            c.tree.base_commit = "base".into()
        }),
        ("a Worktree of another owner", |c| {
            c.tree.owner.0 = "other".into()
        }),
        ("a Worktree of another Workspace", |c| {
            c.tree.workspace_id.0 = "other".into()
        }),
    ];
    for (fact, change) in changes {
        let refused = end(change);
        assert!(
            matches!(refused, Err(SandboxStoreError::Conflict)),
            "{fact}"
        );
    }

    // The rule names each fact of the reservation by itself.
    let place = Place {
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
    };
    let created = Created {
        place,
        operation: Some(CREATE),
    };
    let parent = FailedParent {
        created,
        status: SandboxStatus::Failed,
    };
    let agent = WaitingAgent {
        id: "agent",
        worktree: "tree",
        created,
        status: AgentStatus::Starting,
        stop_requested: false,
        work_leased: false,
        runtime_unused: true,
    };
    let tree = EmptyTree {
        id: "tree",
        agent: Some("agent"),
        place,
        status: WorktreeStatus::Creating,
        empty: true,
    };
    let lease = LeaseObservation {
        id: CREATE,
        kind: MajorOpKind::StartAgent,
        fence: 1,
        owner: "unclaimed",
        until_ms: 0,
        deadline_ms: 0,
        phase: OpExecPhase::Executing,
        origin: 1,
    };
    let ends = |agent, tree| ends_with_parent(parent, agent, Some(&lease), tree);
    assert!(ends(agent, tree));
    let stopped = WaitingAgent {
        stop_requested: true,
        ..agent
    };
    let working = WaitingAgent {
        work_leased: true,
        ..agent
    };
    assert!(!ends(stopped, tree) && !ends(working, tree));
    let other = EmptyTree {
        agent: Some("other"),
        ..tree
    };
    assert!(!ends(agent, other));
}

fn lease(create: &mut Create, change: fn(&mut ActiveOpLease)) {
    let mut lease = create.agent.operation_lease().unwrap().clone();
    change(&mut lease);
    create.agent.hydrate_operation_lease(Some(lease));
}

#[tokio::test]
async fn an_open_message_needs_its_waiting_command() {
    assert!(command_fits(false, false, false) && command_fits(true, true, true));
    for (recorded, pending, message) in [
        (false, false, true),
        (false, true, false),
        (false, true, true),
        (true, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        assert!(!command_fits(recorded, pending, message));
    }

    let mut start = create();
    message(&mut start.agent);
    let tree = || Some(worktree_document(&start.tree).unwrap());
    let reads = [("find", "agents"), ("find", "worktrees")];
    for (recorded, pending) in [(false, false), (true, false)] {
        let (ended, commands, effects) = start
            .end(Some(start.row()), tree(), Some(&start.workspace), |store| {
                store.command = recorded.then(|| (command().receipt, false));
                store.pending = pending;
            })
            .await;
        assert!(conflict(&ended));
        assert_eq!(steps(&commands), expected(&reads));
        assert!(effects.is_empty());
    }
    // A leased Worktree is not found, and nothing is written then.
    let (ended, commands, _) = start
        .end(Some(start.row()), None, Some(&start.workspace), |_| ())
        .await;
    assert!(conflict(&ended));
    assert_eq!(steps(&commands), expected(&reads));

    let (ended, commands, effects) = start
        .end(Some(start.row()), tree(), Some(&start.workspace), |store| {
            store.command = Some((command().receipt, false));
            store.pending = true;
        })
        .await;
    ended.unwrap();
    assert_eq!(effects, ["scan", "event", "settle"]);
    let written = [
        ("update", "agents"),
        ("insert", "agent_log"),
        ("update", "worktrees"),
        ("update", "agents"),
    ];
    let writes: Vec<_> = steps(&commands)
        .into_iter()
        .filter(|(name, _)| name != "find")
        .collect();
    assert_eq!(writes, expected(&written));
    let commands = commands.lock().unwrap();
    let last = commands
        .iter()
        .rfind(|command| command.contains_key("update"));
    let last = last.unwrap().get_array("updates").unwrap()[0].clone();
    let settled = last.as_document().unwrap().get_document("u").unwrap();
    let settled = settled.get_document("$set").unwrap();
    let settled = settled.get_document(SETTLED).unwrap();
    assert_eq!(settled.get_str("operation_id").unwrap(), CREATE);
    assert_eq!(settled.get_i64("op_fence").unwrap(), 1);
}
