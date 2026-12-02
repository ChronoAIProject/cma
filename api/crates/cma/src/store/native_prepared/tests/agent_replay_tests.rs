use super::open_ready_fixture::{retained_step_completed, seed_retained_claim};
use super::*;
use crate::sandbox::prepared_create_replay_test_support::ExecutedCreate;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::AgentEffect;
use layer3_adapter::{AgentHomeRequest, WorktreeRequest};
use mongodb::bson::Document;

pub(in crate::store) async fn hierarchy(
    store: &MongoSandboxStore,
) -> (Agent, Sandbox, Workspace, Worktree) {
    hierarchy_with_claims(store, false, false, false).await
}

pub(super) async fn hierarchy_with_claims(
    store: &MongoSandboxStore,
    sandbox_claim: bool,
    workspace_claim: bool,
    installation_proof: bool,
) -> (Agent, Sandbox, Workspace, Worktree) {
    open_ready_fixture::install_admission_routing(store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(store).await;
    let request = admission(store, &plan, "owner", "agent-pair").await;
    let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
        unreachable!()
    };
    let SandboxAdmissionResult::Created(mut parent) = admit_at(store, request, NOW).await.unwrap()
    else {
        panic!("fresh")
    };
    if installation_proof {
        let revision = parent.revision;
        parent.work.prepared_installation_digest =
            store.completed_installation_digest(&parent).await.unwrap();
        assert!(parent.work.prepared_installation_digest.is_some());
        parent.revision += 1;
        store.save_sandbox(revision, parent.clone()).await.unwrap();
    }
    if sandbox_claim {
        parent = store
            .clone()
            .with_renewable_work(true)
            .claim_sandbox_work(&parent.id, "prepared-parent", NOW.into(), lease_deadline())
            .await
            .unwrap()
            .unwrap();
    }
    let previous = parent.revision;
    parent.lifecycle.home = record.payload.home.clone();
    parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
    parent.credential.reaches = record.payload.plan.reaches.clone();
    parent.work.execution = Some(record.payload.plan.execution);
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let mut workspace = store
        .get_workspace(&record.payload.workspaces[0].id)
        .await
        .unwrap()
        .expect("staged prepared workspace");
    assert_eq!(workspace.sandbox_id, parent.id);
    assert_eq!(
        workspace.origin,
        WorkspaceOrigin::SandboxProfile { index: 0 }
    );
    assert_eq!(workspace.status, WorkspaceStatus::Preparing);
    if workspace_claim {
        workspace = store
            .clone()
            .with_renewable_work(true)
            .claim_workspace_work(
                &workspace.id,
                "prepared-workspace",
                NOW.into(),
                lease_deadline(),
            )
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
    workspace.ready_at = Some(NOW.into());
    workspace.work.reset_schedule(NOW.into());
    workspace.revision += 1;
    store
        .save_workspace(workspace.revision - 1, workspace.clone())
        .await
        .unwrap();
    parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.work.settle(NOW.into());
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let staged = store
        .get_agent(&record.payload.workspaces[0].agents[0].id)
        .await
        .unwrap()
        .expect("staged prepared agent");
    assert_eq!(staged.sandbox_id, parent.id);
    assert_eq!(staged.workspace_id, workspace.id);
    assert_eq!(staged.origin, AgentOrigin::Lifecycle { operation_id });
    assert_eq!(
        staged.work.warm_conversation_id.as_deref(),
        Some("prepared-session")
    );
    store
        .worktrees
        .update_one(
            doc! { "_id": staged.worktree_id.as_str() },
            doc! { "$unset": { "op_lease": "" } },
        )
        .await
        .unwrap();
    let agent = seed_retained_claim(store, staged, "pair-worker").await;
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    (agent, parent, workspace, tree)
}

pub(in crate::store) fn intent(
    agent: &Agent,
    parent: &Sandbox,
    workspace: &Workspace,
    tree: &Worktree,
) -> AgentWorkMutation {
    let worktree = WorktreeRequest::new(
        "worktree:workspace:wt-1:add:v1",
        &workspace.name,
        &tree.name,
        tree.base_commit.clone(),
    );
    let home = AgentHomeRequest::new(
        format!("agent:{}:home:create:v1", agent.id),
        crate::sandbox::runtime_options(agent, parent, tree),
        agent.profile.content.system_prompt.clone(),
        vec![],
    );
    let lease = agent.operation_lease().unwrap();
    assert_eq!(lease.owner_member, "pair-worker");
    let mut next = agent.clone();
    next.work.cleanup_debt = vec![
        AgentCleanupDebt {
            effect: AgentEffect::AddWorktree,
            operation_id: worktree.operation_id,
            request_sha256: worktree.request_sha256,
        },
        AgentCleanupDebt {
            effect: AgentEffect::MaterializeHome,
            operation_id: home.operation_id,
            request_sha256: home.request_sha256,
        },
    ];
    next.revision += 1;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "pair-worker".into(),
        fence: lease.op_fence,
        agent: next,
        worktree: None,
        appended_at: NOW.into(),
        sandbox_event: None,
        agent_logs: vec![],
    }
}

pub(in crate::store) fn completion(agent: &Agent) -> AgentWorkMutation {
    let lease = agent.operation_lease().unwrap();
    assert_eq!(lease.owner_member, "pair-worker");
    let mut next = agent.clone();
    next.work.receipts = next
        .work
        .cleanup_debt
        .drain(..)
        .map(|debt| AgentWorkReceipt {
            effect: debt.effect,
            operation_id: debt.operation_id,
            request_sha256: debt.request_sha256,
            completed_at: NOW.into(),
        })
        .collect();
    next.work.ready_at = NOW.into();
    next.work.lease = None;
    next.work.attempts = 0;
    next.revision += 1;
    next.conversation.last_seq += 2;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "pair-worker".into(),
        fence: lease.op_fence,
        agent: next,
        worktree: None,
        appended_at: NOW.into(),
        sandbox_event: None,
        agent_logs: vec![
            retained_step_completed("add_worktree"),
            retained_step_completed("materialize_home"),
        ],
    }
}

#[derive(Debug, PartialEq)]
struct CreatePublication {
    sandbox: Document,
    workspace: Document,
    worktree: Document,
    agent: Document,
    reservation: Document,
    commands: Vec<Document>,
    events: Vec<SandboxEvent>,
    logs: Vec<AgentLogEntry>,
}

async fn create_publication(
    store: &MongoSandboxStore,
    receipt: &PreparedCreateReceipt,
    database: &mongodb::Database,
) -> CreatePublication {
    let sandbox = &receipt.parent.id;
    let workspace = &receipt.lineage.reserved.workspaces[0];
    let agent = &workspace.agents[0];
    let commands = database.collection::<Document>("agent_commands");
    let rows = [
        (&store.sandboxes, sandbox.as_str()),
        (&store.workspaces, workspace.id.as_str()),
        (&store.worktrees, agent.worktree_id.as_str()),
        (&store.agents, agent.id.as_str()),
        (&store.native_prepared, sandbox.as_str()),
    ];
    let mut snapshot = Vec::with_capacity(rows.len());
    for (collection, id) in rows {
        snapshot.push(
            collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap(),
        );
    }
    let [sandbox_row, workspace_row, worktree_row, agent_row, reservation] =
        <[Document; 5]>::try_from(snapshot).unwrap();
    CreatePublication {
        sandbox: sandbox_row,
        workspace: workspace_row,
        worktree: worktree_row,
        agent: agent_row,
        reservation,
        commands: commands
            .find(doc! {"agent_id": agent.id.as_str()})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap(),
        events: store.sandbox_events(sandbox, 0, 100).await.unwrap(),
        logs: store.agent_log(&agent.id, 0, 100).await.unwrap(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_publishes_exact_receipts_and_transactional_parent_fences() {
    let fixture = ExecutedCreate::new().await;
    let ExecutedCreate {
        database,
        store,
        custody,
        operation,
        receipt,
        at,
    } = &fixture;
    assert_eq!(operation.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    let staged = create_publication(store, receipt, database).await;
    assert_eq!(staged.sandbox.get_str("status").unwrap(), "provisioning");
    assert_eq!(staged.workspace.get_str("status").unwrap(), "preparing");
    assert_eq!(staged.worktree.get_str("status").unwrap(), "creating");
    assert_eq!(staged.agent.get_str("status").unwrap(), "starting");
    assert!(staged.agent.get("op_create_prepared_result").is_none());
    let [pending] = staged.commands.as_slice() else {
        panic!("one prepared startup command")
    };
    assert_eq!(pending.get_str("status").unwrap(), "pending_startup");

    assert_eq!(
        store
            .commit_prepared_create(operation, custody, fixture.receipt(), at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let published = create_publication(&reopened, receipt, database).await;
    assert_eq!(published.sandbox.get_str("status").unwrap(), "active");
    assert_eq!(published.workspace.get_str("status").unwrap(), "ready");
    assert_eq!(published.worktree.get_str("status").unwrap(), "ready");
    assert_eq!(published.agent.get_str("status").unwrap(), "ready");
    let workspace = &receipt.lineage.reserved.workspaces[0];
    let agent_id = &workspace.agents[0].id;
    let publication_events = [
        SandboxEventKind::WorkspaceReady {
            workspace_id: workspace.id.clone(),
            resolved_commit: receipt.resources.receipt.resources.base_commit.clone(),
        },
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent_id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        },
    ];
    assert_eq!(
        &published.events[..staged.events.len()],
        staged.events.as_slice()
    );
    assert!(published.events[staged.events.len()..]
        .iter()
        .map(|event| &event.kind)
        .eq(&publication_events));
    assert_eq!(
        published
            .sandbox
            .get_document("op_terminal_result")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        i64::try_from(operation.lease.op_fence).unwrap()
    );
    assert_eq!(
        published
            .agent
            .get_document("op_create_prepared_result")
            .unwrap(),
        &mongodb::bson::serialize_to_document(&receipt.resources).unwrap(),
    );
    assert_eq!(
        published.workspace.get("op_lease"),
        staged.workspace.get("op_lease")
    );
    assert_eq!(
        published.worktree.get("op_lease"),
        staged.worktree.get("op_lease")
    );
    let [queued] = published.commands.as_slice() else {
        panic!("one released startup command")
    };
    assert_eq!(queued.get_str("status").unwrap(), "queued");
    assert_eq!(queued.get("_id"), pending.get("_id"));
    assert_eq!(
        queued
            .get_document("record")
            .unwrap()
            .get_document("receipt")
            .unwrap(),
        pending
            .get_document("record")
            .unwrap()
            .get_document("receipt")
            .unwrap(),
    );

    assert_eq!(
        reopened
            .commit_prepared_create(operation, custody, fixture.receipt(), at)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        create_publication(&reopened, receipt, database).await,
        published
    );
    let mut changed = fixture.receipt();
    changed.resources.receipt.output_stream_id = uuid::Uuid::from_u128(2);
    assert_ne!(changed.resources, receipt.resources);
    assert_eq!(
        reopened
            .commit_prepared_create(operation, custody, changed, at)
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(
        create_publication(&reopened, receipt, database).await,
        published
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_refuses_changed_boot_owner_profile_home_and_debt() {
    let (client, name, store) = database().await;
    let (agent, parent, workspace, tree) = hierarchy(&store).await;
    for kind in 0..7 {
        let (mut a, mut p, mut w, mut t) = (
            agent.clone(),
            parent.clone(),
            workspace.clone(),
            tree.clone(),
        );
        match kind {
            0 => p.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32)),
            1 => p.lifecycle.home.as_mut().unwrap().request.volume_id = "foreign".into(),
            2 => a.owner = SubjectId::new("foreign"),
            3 => w.profile.id = WorkspaceProfileId("wsp_foreign".into()),
            4 => t.base_commit = "d".repeat(40),
            5 => a.work.warm_conversation_id = Some("foreign".into()),
            6 => {
                a.work.cleanup_debt = vec![AgentCleanupDebt {
                    effect: AgentEffect::AddWorktree,
                    operation_id: "foreign".into(),
                    request_sha256: "e".repeat(64),
                }]
            }
            _ => unreachable!(),
        }
        assert!(
            !store
                .prepared_agent_replay_matches(&a, &p, &w, &t)
                .await
                .unwrap(),
            "case {kind}"
        );
    }
    let mut bad = intent(&agent, &parent, &workspace, &tree);
    bad.agent.work.cleanup_debt[0].request_sha256 = "e".repeat(64);
    assert!(matches!(
        store.commit_agent_work(bad).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_publication_refuses_parent_pause_after_intent() {
    let fixture = ExecutedCreate::new().await;
    let ExecutedCreate {
        database,
        store,
        custody,
        operation,
        receipt,
        at,
    } = &fixture;
    let sandbox_id = receipt.parent.id.clone();
    assert_eq!(
        store
            .commit_prepared_create(operation, custody, fixture.receipt(), at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let published = create_publication(store, receipt, database).await;
    let active = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    let command = SandboxLifecycleCommand::pause(
        sandbox_id.clone(),
        active.owner.clone(),
        layer2_core::now_rfc3339(),
        None,
    )
    .at_revision(active.revision);
    let SandboxLifecycleCommandResult::Accepted(pause) =
        store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("owner Pause must be accepted after Create");
    };
    assert_eq!(
        pause.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(pause.sandbox.status, SandboxStatus::Pausing);
    let pause_lease = pause.sandbox.in_flight_operation().unwrap();
    assert_eq!(pause_lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pause_lease.op_fence, operation.lease.op_fence + 1);
    let before_replay = create_publication(store, receipt, database).await;
    assert_eq!(
        before_replay.agent.get("op_create_prepared_result"),
        published.agent.get("op_create_prepared_result"),
    );
    assert_eq!(before_replay.commands, published.commands);
    assert_eq!(
        store
            .commit_prepared_create(operation, custody, fixture.receipt(), at)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(
        store.get_sandbox(&sandbox_id).await.unwrap(),
        Some(pause.sandbox)
    );

    assert_eq!(
        create_publication(store, receipt, database).await,
        before_replay
    );
    database.drop().await.unwrap();
}
