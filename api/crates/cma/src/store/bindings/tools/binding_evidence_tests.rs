use super::*;
use crate::store::bindings::mongo_tests;
use layer2_core::sandbox::binding::{BindingState, BindingWork, ExistingBindingAgent};
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::{AgentId, WorktreeId};

pub(super) fn borrowed_pair(
    template: &ProviderBinding,
    binding_id: &str,
    agent_id: AgentId,
    worktree_id: WorktreeId,
) -> (ProviderBinding, BindingConversation) {
    let mut borrowed = template.clone();
    borrowed.binding_id = binding_id.into();
    borrowed.key_sha256 = layer2_core::profiles::content_digest(&binding_id).unwrap();
    borrowed.existing_agent = Some(ExistingBindingAgent {
        agent_id,
        worktree_id,
    });
    borrowed.tool_endpoint = None;
    borrowed.profile.environment = None;
    borrowed.level = 1;
    borrowed.state = BindingState::Ready;
    borrowed.work = BindingWork::Idle;
    borrowed.revision = 1;
    let conv = BindingConversation::new(
        &borrowed,
        "ignored_existing".into(),
        mongo_tests::NOW.into(),
    )
    .unwrap();
    (borrowed, conv)
}

pub(super) async fn attach_borrowed(
    store: &MongoSandboxStore,
    template: &ProviderBinding,
    binding_id: &str,
    agent_id: AgentId,
    worktree_id: WorktreeId,
) {
    let (borrowed, conv) = borrowed_pair(template, binding_id, agent_id, worktree_id);
    store.save_binding(None, borrowed.clone()).await.unwrap();
    store
        .save_binding_conversation(borrowed.revision, None, conv)
        .await
        .unwrap();
}

pub(super) async fn insert_ordinary_agent(
    store: &MongoSandboxStore,
    template_sandbox: &layer2_core::sandbox::Sandbox,
    template_agent: &layer2_core::sandbox::Agent,
    creation_key: &str,
) -> layer2_core::sandbox::Agent {
    let mut sandbox = template_sandbox.clone();
    sandbox.id = layer2_core::SandboxId::generate();
    sandbox.name = format!("ordinary-{creation_key}");
    sandbox.credential.source = layer2_core::sandbox::SandboxCredentialSource::Managed;
    sandbox.credential.current = None;
    sandbox.credential.delivered = false;
    sandbox.credential.key_generation = 0;
    store
        .sandboxes
        .insert_one(crate::store::sandboxes::sandbox_document(&sandbox, 1).unwrap())
        .await
        .unwrap();
    let mut agent = template_agent.clone();
    agent.id = AgentId::generate();
    agent.sandbox_id = sandbox.id;
    agent.worktree_id = WorktreeId::generate();
    agent.creation_key = creation_key.into();
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    agent
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_managed_binding_owner_mismatch_refuses_while_ordinary_and_borrowed_allow_none() {
    let (client, database, store) = mongo_tests::fixture().await;
    let db = client.database(&database);
    let (binding, conversation, request) = tests::setup(&store).await;
    let runtime = RuntimeHandle("provider-runtime".into());
    let source = MongoProviderToolSource::new(Arc::new(store.clone()));

    let managed = store
        .get_agent(&conversation.agent_id)
        .await
        .unwrap()
        .unwrap();
    let managed_sandbox = store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();

    let ordinary =
        insert_ordinary_agent(&store, &managed_sandbox, &managed, "manual-ordinary-agent").await;
    let borrowed_only =
        insert_ordinary_agent(&store, &managed_sandbox, &managed, "manual-borrowed-only").await;
    attach_borrowed(
        &store,
        &binding,
        "borrowed-only-binding",
        borrowed_only.id.clone(),
        borrowed_only.worktree_id.clone(),
    )
    .await;

    let make_request = |agent_id: &AgentId| {
        let mut opts = request.options.clone();
        opts.slot = layer3_adapter::AgentSlot(agent_id.to_string());
        AgentOpenRequest::new(format!("agent:{agent_id}:open:v1"), opts, None)
    };

    // 1. Valid managed association resolves cleanly.
    assert!(source
        .resolve(&runtime, &request, 1)
        .await
        .unwrap()
        .is_some());

    // 2. Ordinary Agent resolves to Ok(None).
    assert!(source
        .resolve(&runtime, &make_request(&ordinary.id), 1)
        .await
        .unwrap()
        .is_none());

    // 3. Agent with borrowed associations only resolves to Ok(None).
    assert!(source
        .resolve(&runtime, &make_request(&borrowed_only.id), 1)
        .await
        .unwrap()
        .is_none());

    // 4. Valid managed Agent with ONLY its persisted conversation owner changed
    // MUST be refused rather than silently opening without the Event Gateway tool.
    let updated = store
        .bindings
        .conversations
        .update_one(
            doc! {
                "binding_id": &binding.binding_id,
                "generation": integer(binding.generation).unwrap(),
                "record.agent_id": conversation.agent_id.as_str(),
            },
            doc! {"$set": {"record.owner": "other-owner"}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    assert!(matches!(
        source.resolve(&runtime, &request, 1).await,
        Err(AdapterError::Rejected(_))
    ));

    // Even if the conversation row is missing altogether on a managed binding
    // Agent whose binding requires a tool endpoint, open must still be refused.
    store
        .bindings
        .conversations
        .delete_one(doc! {
            "binding_id": &binding.binding_id,
            "generation": integer(binding.generation).unwrap(),
            "record.agent_id": conversation.agent_id.as_str(),
        })
        .await
        .unwrap();
    assert!(matches!(
        source.resolve(&runtime, &request, 1).await,
        Err(AdapterError::Rejected(_))
    ));

    db.drop().await.unwrap();
}
