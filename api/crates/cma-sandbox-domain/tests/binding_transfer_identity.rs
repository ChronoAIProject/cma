use cma_sandbox_domain::binding::transfer_records::{
    ProfileTransferReceipt, ProfileTransferRequest,
};
use cma_types::{resource_access::ResourceOwner, AgentId, SubjectId, WorktreeId};

#[test]
fn transfer_equality_includes_exact_owner_scope_and_generations() {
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
    let receipt = ProfileTransferReceipt {
        request,
        source_conversation_id: "retired-conversation".into(),
        destination_generation: 7,
        destination_agent_id: AgentId("new-agent".into()),
        destination_worktree_id: WorktreeId("new-worktree".into()),
    };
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
