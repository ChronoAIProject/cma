use cma_sandbox_domain::binding::model::{BindingConversation, BindingConversationState};
use cma_sandbox_domain::binding::transfer_records::{
    ProfileTransferReceipt, ProfileTransferRequest,
};
use cma_types::{
    resource_access::ResourceOwner, AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

#[test]
fn transfer_equality_includes_exact_owner_scope_and_generations() {
    let receipt = transfer_receipt();
    let wire = serde_json::to_value(&receipt).unwrap();
    assert_eq!(
        serde_json::from_value::<ProfileTransferReceipt>(wire).unwrap(),
        receipt
    );
    let mut other = receipt.clone();
    other.request.owner = ResourceOwner::Organization {
        subject: SubjectId("owner".into()),
    };
    assert_ne!(other, receipt);
    other = receipt.clone();
    other.request.expected_incarnation += 1;
    assert_ne!(other, receipt);
    other = receipt.clone();
    other.destination_generation += 1;
    assert_ne!(other, receipt);
    other = receipt.clone();
    other.destination_worktree_id = WorktreeId("other-tree".into());
    assert_ne!(other, receipt);
}

fn transfer_receipt() -> ProfileTransferReceipt {
    let request = ProfileTransferRequest {
        source_binding_id: "source".into(),
        destination_binding_id: "destination".into(),
        conversation_id: "conversation".into(),
        expected_agent_id: AgentId("retained-agent".into()),
        expected_generation: 4,
        expected_destination_generation: 7,
        expected_incarnation: 2,
        owner: ResourceOwner::Person {
            subject: SubjectId("owner".into()),
        },
        manager: SubjectId("manager".into()),
        operation_id: "operation".into(),
        request_digest: "digest".into(),
    };
    ProfileTransferReceipt {
        request,
        source_conversation_id: "retired-conversation".into(),
        destination_generation: 7,
        destination_agent_id: AgentId("new-agent".into()),
        destination_worktree_id: WorktreeId("new-worktree".into()),
    }
}

#[test]
fn conversation_equality_keeps_transfer_custody_and_exact_revision() {
    let conversation = BindingConversation {
        binding_id: "binding".into(),
        profile_transfer: Some(Box::new(transfer_receipt())),
        borrowed: false,
        generation: 7,
        conversation_id: "conversation".into(),
        owner: SubjectId("owner".into()),
        sandbox_id: SandboxId("sandbox".into()),
        workspace_id: WorkspaceId("workspace".into()),
        agent_id: AgentId("new-agent".into()),
        worktree_id: WorktreeId("new-worktree".into()),
        state: BindingConversationState::Ready,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:01Z".into(),
        revision: 2,
    };
    let stored = serde_json::to_value(&conversation).unwrap();
    assert_eq!(
        serde_json::from_value::<BindingConversation>(stored).unwrap(),
        conversation,
    );
    let mut changed = conversation.clone();
    changed.revision += 1;
    assert_ne!(changed, conversation);
    changed = conversation.clone();
    changed
        .profile_transfer
        .as_mut()
        .unwrap()
        .request
        .expected_incarnation += 1;
    assert_ne!(changed, conversation);
    changed = conversation.clone();
    changed.profile_transfer = None;
    assert_ne!(changed, conversation);
}

#[test]
fn conversation_validation_preserves_transfer_refusal_order() {
    let mut receipt = transfer_receipt();
    receipt.request.operation_id = "a".repeat(64);
    receipt.request.request_digest = "b".repeat(64);

    let mut bounded = receipt.request.clone();
    bounded.expected_agent_id = AgentId("é".repeat(64));
    assert!(bounded.validate().is_ok());
    bounded.expected_agent_id.0.push('a');
    assert!(bounded.validate().is_err());

    receipt.request.owner = ResourceOwner::Organization {
        subject: SubjectId("owner".into()),
    };
    let mut conversation = BindingConversation {
        binding_id: receipt.request.source_binding_id.clone(),
        borrowed: false,
        generation: receipt.request.expected_generation,
        conversation_id: receipt.source_conversation_id.clone(),
        owner: SubjectId("owner".into()),
        sandbox_id: SandboxId("sandbox".into()),
        workspace_id: WorkspaceId("workspace".into()),
        agent_id: receipt.request.expected_agent_id.clone(),
        worktree_id: WorktreeId("old-worktree".into()),
        state: BindingConversationState::Retired,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:01Z".into(),
        revision: 1,
        profile_transfer: Some(Box::new(receipt)),
    };
    assert_eq!(conversation.validate(), Ok(()));

    let mut wrong = conversation.clone();
    wrong.revision = 0;
    wrong
        .profile_transfer
        .as_mut()
        .unwrap()
        .request
        .expected_generation = 0;
    assert_eq!(
        wrong.validate(),
        Err("invalid binding conversation record".into())
    );

    let mut wrong = conversation.clone();
    let transfer = wrong.profile_transfer.as_mut().unwrap();
    transfer.request.expected_generation = 0;
    transfer.destination_generation += 1;
    assert_eq!(
        wrong.validate(),
        Err(
            cma_sandbox_domain::binding::error::BindingError::InvalidRequest(
                "invalid profile transfer".into()
            )
            .to_string()
        )
    );

    let transfer = conversation.profile_transfer.as_mut().unwrap();
    transfer.destination_generation += 1;
    assert_eq!(
        conversation.validate(),
        Err("profile transfer receipt disagrees with retired source".into())
    );
}

#[test]
fn binding_creation_key_binds_exact_generation_and_conversation() {
    let mut conversation = BindingConversation {
        binding_id: "binding".into(),
        profile_transfer: None,
        borrowed: false,
        generation: 7,
        conversation_id: "conversation".into(),
        owner: SubjectId("owner".into()),
        sandbox_id: SandboxId("sandbox".into()),
        workspace_id: WorkspaceId("workspace".into()),
        agent_id: AgentId("agent".into()),
        worktree_id: WorktreeId("worktree".into()),
        state: BindingConversationState::Ready,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:01Z".into(),
        revision: 2,
    };
    let legacy = cma_types::content_digest(&(
        &conversation.binding_id,
        conversation.generation,
        &conversation.conversation_id,
    ))
    .unwrap();
    let key = conversation.creation_key().unwrap();
    assert_eq!(key, format!("binding:{legacy}"));

    conversation.revision += 1;
    assert_eq!(conversation.creation_key().unwrap(), key);
    conversation.generation += 1;
    assert_ne!(conversation.creation_key().unwrap(), key);
    conversation.generation -= 1;
    conversation.conversation_id = "other-conversation".into();
    assert_ne!(conversation.creation_key().unwrap(), key);
}
