//! Exercise the retained GET root after real gated adoption, without mutation.
use super::*;
use crate::store::agent_log_segments::{publication, writer_gate as gate};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use layer2_core::sandbox::store::AgentLogPublicationIdentity;

pub(super) async fn fixture(suffix: &str) -> (Client, String, MongoSandboxStore, Agent) {
    let (client, name) = database(suffix).await;
    let db = client.database(&name);
    segments::schema::migrate(&db).await.unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = ready_source(&store, suffix).await;
    let agent = adopt(&store, &agent, AgentLogKind::ConversationGap { frames: 1 }).await;
    (client, name, store, agent)
}

pub(super) async fn adopted_starting_fixture(
    suffix: &str,
) -> (Client, String, MongoSandboxStore, Agent) {
    let (client, name) = database(suffix).await;
    let db = client.database(&name);
    segments::schema::migrate(&db).await.unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut parent = crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox(
        "sbx_segment_startup",
    );
    parent.lifecycle.home = Some(Box::new(
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&parent.id),
    ));
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.boot_id = Some("c".repeat(32));
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_segment_startup", "segment-startup");
    let admission = agent_admission(&workspace, "segment-startup", "segment_startup");
    store.create_workspace(workspace).await.unwrap();
    let created = created_agent(store.admit_agent(admission).await.unwrap());
    let agent = adopt(
        &store,
        &created.agent,
        AgentLogKind::AvailableCommandsSet { commands: vec![] },
    )
    .await;
    assert_eq!(agent.status, AgentStatus::Starting);
    (client, name, store, agent)
}

pub(super) async fn adopt(store: &MongoSandboxStore, agent: &Agent, kind: AgentLogKind) -> Agent {
    let db = store.client.database(&store.agents.namespace().db);
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    gate::replace(
        &db,
        gate::GateName::Segments,
        0,
        gate::Policy {
            enabled: true,
            agents: vec![agent.id.to_string()],
            ..Default::default()
        },
        &mut session,
    )
    .await
    .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let identity = AgentLogPublicationIdentity {
        key: "retained-assessment-adoption".into(),
        appended_at: NOW.into(),
        fingerprint: publication::request_digest(&kind)
            .unwrap()
            .bytes
            .try_into()
            .unwrap(),
    };
    store
        .append_agent_log_keyed(&agent.id, &identity, kind)
        .await
        .unwrap();
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 2);
    agent
}

pub(super) async fn ready_source(store: &MongoSandboxStore, suffix: &str) -> Agent {
    crate::store::migrations::agent_log_source_keys::prepare_for_test(
        &store.client.database(&store.agents.namespace().db),
    )
    .await;
    ready_conversation_fixture(store, suffix).await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn segmented_source_contains_one_admission_and_one_numbered_open() {
    let (client, name, store, agent) = fixture("segmented_open").await;
    let logs = store.agent_log(&agent.id, 0, 10).await.unwrap();
    assert_eq!(
        logs.into_iter().map(|entry| entry.kind).collect::<Vec<_>>(),
        [
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
            },
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 1,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
            AgentLogKind::ConversationGap { frames: 1 },
        ]
    );
    assert!(agent.work.is_settled());
    assert_eq!(agent.operation_fence(), 1);
    client.database(&name).drop().await.unwrap();
}

async fn rows(store: &MongoSandboxStore, agent: &Agent) -> Vec<Document> {
    let mut result = Vec::new();
    for (collection, id) in [
        (&store.agents, agent.id.as_str()),
        (&store.workspaces, agent.workspace_id.as_str()),
        (&store.sandboxes, agent.sandbox_id.as_str()),
    ] {
        result.push(
            collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap(),
        );
    }
    result
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_assessment_reads_segmented_history_and_rejects_corruption_without_writes() {
    let (client, name, store, agent) = fixture("retained_segmented").await;
    let before = rows(&store, &agent).await;
    let snapshot = store
        .retained_runtime_recovery_snapshot(&agent.sandbox_id)
        .await
        .unwrap();
    assert_eq!(snapshot.agents, vec![agent.clone()]);
    assert_eq!(snapshot.workspaces.len(), 1);
    assert_eq!(rows(&store, &agent).await, before);
    // A malformed v2 envelope cannot select the legacy reader or create an
    // audit/quarantine write as a side effect of the assessment.
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"agent_log_incarnation": "mismatched-incarnation"}},
        )
        .await
        .unwrap();
    let corrupt = rows(&store, &agent).await;
    assert!(store
        .retained_runtime_recovery_snapshot(&agent.sandbox_id)
        .await
        .is_err());
    assert_eq!(rows(&store, &agent).await, corrupt);
    assert_eq!(
        store.agent_log.count_documents(doc! {}).await.unwrap(),
        agent.conversation.last_seq
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_assessment_refuses_oversized_workspaces_before_mutation() {
    let (client, name, store, agent) = fixture("retained_child_bound").await;
    let original = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let before = rows(&store, &agent).await;
    let mut children = Vec::new();
    for index in 0..512 {
        let mut workspace = original.clone();
        workspace.id = WorkspaceId(format!("retained-workspace-{index:04}"));
        workspace.name = format!("retained-workspace-{index:04}");
        workspace.path = format!("/home/cma/{}", workspace.name);
        children.push(crate::store::workspaces::workspace_document(&workspace).unwrap());
    }
    store.workspaces.insert_many(children).await.unwrap();
    assert!(matches!(
        store
            .retained_runtime_recovery_snapshot(&agent.sandbox_id)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(rows(&store, &agent).await, before);
    assert_eq!(
        store.workspaces.count_documents(doc! {}).await.unwrap(),
        513
    );
    client.database(&name).drop().await.unwrap();
}
