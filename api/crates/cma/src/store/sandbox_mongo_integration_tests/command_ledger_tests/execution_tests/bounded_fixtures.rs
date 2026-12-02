use super::*;
use crate::store::agent_log_integrity::INTEGRITY_FIELD;
use crate::store::agents::agent_replacement_fields;

pub(in super::super) async fn prepare_history(
    store: MongoSandboxStore,
    agent: Agent,
    count: u64,
) -> (MongoSandboxStore, Agent) {
    let agent = seed_history(&store, agent, count).await;
    let store = store
        .prepare_bounded_admission(std::slice::from_ref(&agent.id))
        .await
        .unwrap();
    (store, agent)
}

pub(super) async fn seed_history(store: &MongoSandboxStore, mut agent: Agent, count: u64) -> Agent {
    assert!(count >= 6);
    // Replace the legacy test helper's deliberately incomplete first event.
    store
        .agent_log
        .delete_many(doc! { "agent_id": agent.id.as_str() })
        .await
        .unwrap();
    let mut kinds = vec![
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
    ];
    kinds.resize(
        count as usize - 4,
        AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::None,
        },
    );
    kinds.extend([
        AgentLogKind::TurnStarted {
            turn_sequence: count - 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
        AgentLogKind::TurnCompleted {
            turn_sequence: count - 3,
        },
    ]);
    let rows = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| {
            log_document(&AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: index as u64 + 1,
                appended_at: NOW.into(),
                kind,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    store.agent_log.insert_many(rows).await.unwrap();
    agent.conversation.last_seq = count;
    agent.revision += 1;
    let mut fields = agent_replacement_fields(&agent).unwrap();
    fields.insert("last_seq", count as i64);
    store
        .agents
        .update_one(
            doc! { "_id": agent.id.as_str() },
            // This fixture replaces the legacy history before initialization.
            // The old helper's tail hash cannot describe the replacement rows.
            doc! { "$set": fields, "$unset": { INTEGRITY_FIELD: "" } },
        )
        .await
        .unwrap();
    agent
}

pub(super) async fn composed_with_input_history(
    client: &Client,
    name: &str,
    credentials: Arc<dyn SandboxCredentialPrerequisite>,
    parent: Sandbox,
    history: Option<(u64, bool)>,
    input: Option<(ConversationInputSender, String)>,
) -> (
    Arc<MongoSandboxStore>,
    Agent,
    Sandbox,
    Arc<crate::commands::ResourceCommandExecution>,
    Arc<Authority>,
    Arc<AtomicUsize>,
) {
    crate::store::migrations::prepare_bindings_for_test(&client.database(name)).await;
    let store = MongoSandboxStore::open(client, name).await.unwrap();
    let mut agent = ready_agent(&parent, "agt_commands");
    if let Some((_, conversation)) = &input {
        agent.conversation.conversation_id = Some(conversation.clone());
    }
    store.create_sandbox(parent.clone()).await.unwrap();
    insert_agent(&store, &agent, NOW).await;
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = workspace.id.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_workspace(workspace).await.unwrap();
    store.create_worktree(worktree).await.unwrap();
    let (store, agent) = if let Some((count, enabled)) = history {
        let (mut store, agent) = prepare_history(store, agent, count).await;
        if !enabled {
            store = store.with_legacy_log_validation();
        }
        (store, agent)
    } else {
        (store, agent)
    };
    let store = Arc::new(store);
    let (execution, authority, sends) = command_execution(
        &store,
        &agent,
        credentials,
        input.map(|(sender, _)| sender),
        false,
    );
    (store, agent, parent, execution, authority, sends)
}
