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
