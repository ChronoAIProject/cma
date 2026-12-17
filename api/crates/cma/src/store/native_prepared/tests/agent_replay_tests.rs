use super::*;
use crate::sandbox::prepared_create_replay_test_support::ExecutedCreate;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::AgentEffect;
use mongodb::bson::Document;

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
    assert_eq!(&published.logs[..staged.logs.len()], staged.logs.as_slice());
    let [opened, ready] = &published.logs[staged.logs.len()..] else {
        panic!("prepared Create must append one open and one Ready event");
    };
    assert_eq!(opened.agent_id, *agent_id);
    assert_eq!(opened.seq, staged.logs.last().unwrap().seq + 1);
    assert_eq!(
        opened.kind,
        layer2_core::sandbox::AgentLogKind::ConversationOpened {
            conversation_id: receipt.resources.receipt.conversation_id.0.to_string(),
            runtime_generation: operation.runtime_generation,
        }
    );
    assert_eq!(ready.seq, opened.seq + 1);
    assert_eq!(
        ready.kind,
        layer2_core::sandbox::AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }
    );
    assert_eq!(
        published.agent.get_i64("last_seq").unwrap(),
        ready.seq as i64
    );
    let ready_agent = reopened.get_agent(agent_id).await.unwrap().unwrap();
    let mut projection = layer2_core::sandbox::AgentLogProjectionState::default();
    for entry in &published.logs {
        projection
            .observe(
                &ready_agent,
                entry,
                layer2_core::sandbox::AgentLogProjectionState::queued_owner(entry),
            )
            .unwrap();
    }
    projection.validate_aggregate(&ready_agent).unwrap();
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
    use crate::store::agent_worker_transaction::prepared_open_fixture::{completion, proof};

    let (client, name, store) = database().await;
    let (agent, parent, workspace, tree) = open_ready_fixture::hierarchy(&store).await;
    let mut session = client.start_session().await.unwrap();
    assert!(
        open_ready_proof_revision(&store, &agent, &parent, &workspace, &tree, &mut session)
            .await
            .unwrap()
            .is_some()
    );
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
            open_ready_proof_revision(&store, &a, &p, &w, &t, &mut session)
                .await
                .unwrap()
                .is_none(),
            "case {kind}"
        );
    }
    // Corrupt the consumed AddWorktree receipt in the stored Agent so the
    // publication transaction must perform its own preparation proof check.
    assert_eq!(agent.work.receipts[0].effect, AgentEffect::AddWorktree);
    let mut bad = agent.clone();
    bad.work.receipts[0].request_sha256 = "e".repeat(64);
    let written = store.agents.update_one(
        doc! { "_id": agent.id.as_str() },
        doc! { "$set": { "record.work.receipts.0.request_sha256": &bad.work.receipts[0].request_sha256 } },
    ).await.unwrap();
    assert_eq!(written.matched_count, 1);
    let stored = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored, bad);
    assert!(
        open_ready_proof_revision(&store, &stored, &parent, &workspace, &tree, &mut session)
            .await
            .unwrap()
            .is_none()
    );
    let open_proof = proof(&stored, &tree);
    let done = completion(&stored, &tree);
    assert_eq!(
        store
            .commit_prepared_agent_open_ready(
                done,
                PreparedAgentOpenContext {
                    sandbox: parent,
                    workspace,
                    worktree: tree
                },
                &open_proof,
            )
            .await,
        Ok(false)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), stored);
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
