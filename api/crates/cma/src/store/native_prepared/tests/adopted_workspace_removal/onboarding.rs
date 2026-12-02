use super::*;
use layer2_core::profiles::store::AgentProfileStore as _;

pub(super) async fn private_profile(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    operation_key: &str,
) -> AgentProfileSnapshot {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let profiles = crate::store::MongoProfileStore::handles(&database);
    let key = crate::agent_lifecycle::inline_profile_key(operation_key, "agent");
    let id = private_agent_profile_id(owner, &key).unwrap();
    let revision = profiles
        .agent_profile_revision(&id, 1)
        .await
        .unwrap()
        .unwrap();
    AgentProfileSnapshot::from(&revision)
}

pub(super) async fn assert_replay(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &layer2_core::sandbox::Workspace,
    (agent_id, worktree_id): (&layer2_core::AgentId, &layer2_core::WorktreeId),
    profile: AgentProfileSnapshot,
    title: &str,
    command: &AdmissionReceipt,
) {
    use layer2_core::sandbox::store::{AgentAdmission, AgentAdmissionResult, AgentAdmissionStore};
    use layer2_core::sandbox::{AgentOrigin, FirstMessagePurpose, FirstMessageRecord};
    let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
        panic!("expected the prepared lifecycle origin");
    };
    let origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.clone(),
    };
    let digest = layer2_core::profiles::content_digest(&origin).unwrap();
    let creation_key = format!("lifecycle:{digest}");
    let event_at = layer2_core::now_rfc3339();
    let mut first = FirstMessageRecord::new(
        creation_key.clone(),
        "Use the retained workspace".to_owned(),
        &event_at,
    )
    .unwrap();
    first.purpose = Some(FirstMessagePurpose::Setup);
    let admission = AgentAdmission {
        binding: None,
        created_by: Some(ResourceActor::Human {
            subject: parent.owner.clone(),
        }),
        owner: parent.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: layer2_core::AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        profile: profile.clone(),
        capabilities: crate::sandbox::runtime_capabilities(
            layer3_adapter::RuntimeContract::V4.capabilities(),
        ),
        title: Some(title.into()),
        first_message: Some(first),
        origin,
        creation_key,
        event_at,
    };
    let Some(AgentAdmissionResult::Existing(creation)) =
        store.replay_agent_admission(&admission).await.unwrap()
    else {
        panic!("expected the original prepared Agent and command");
    };
    assert_eq!(&creation.agent.id, agent_id);
    assert_eq!(&creation.worktree.id, worktree_id);
    assert_eq!(creation.agent.profile, profile);
    let first = creation.agent.conversation.first_message.unwrap();
    let binding = first.common_binding.expect("retained onboarding binding");
    assert_eq!(binding.receipt(), command);
    let matching_agents = store
        .agents
        .count_documents(doc! {"workspace_id": workspace.id.as_str()})
        .await
        .unwrap();
    assert_eq!(matching_agents, 1);
    let matching_commands = store
        .agent_commands
        .count_documents(doc! {"agent_id": agent_id.as_str()})
        .await
        .unwrap();
    assert_eq!(matching_commands, 1);
}
