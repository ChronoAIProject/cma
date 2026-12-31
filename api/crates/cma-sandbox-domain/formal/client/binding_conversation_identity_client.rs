use cma_sandbox_domain::binding::conversation_identity::{
    binding_creation_material, binding_creation_namespace, same_binding_conversation, BindingConversation, BindingConversationState,
};
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use vstd::prelude::*;

verus! {

fn conversation_fixture() -> BindingConversation {
    BindingConversation {
        binding_id: "binding".to_owned(),
        profile_transfer: None,
        borrowed: false,
        generation: 3,
        conversation_id: "conversation".to_owned(),
        owner: SubjectId("owner".to_owned()),
        sandbox_id: SandboxId("sandbox".to_owned()),
        workspace_id: WorkspaceId("workspace".to_owned()),
        agent_id: AgentId("agent".to_owned()),
        worktree_id: WorktreeId("worktree".to_owned()),
        state: BindingConversationState::Ready,
        created_at: "start".to_owned(),
        updated_at: "latest".to_owned(),
        revision: 7,
    }
}

pub fn check_binding_conversation_equality(left: &BindingConversation, right: &BindingConversation) {
    let equal = same_binding_conversation(left, right);
    assert(equal ==> left.revision == right.revision); // checks binding_conversation_equality_rule with binding_conversation_identity_client::check_binding_conversation_equality in binding_transfer_identity::conversation_equality_keeps_transfer_custody_and_exact_revision
    assert(equal ==> left.owner.0@ == right.owner.0@ && (left.profile_transfer is Some) == (right.profile_transfer is Some));
    let mut original = conversation_fixture();
    original.revision = 7;
    let mut newer = conversation_fixture();
    newer.revision = 8;
    let replay = same_binding_conversation(&original, &original);
    let differs = same_binding_conversation(&original, &newer);
    assert(replay && !differs);
}

pub fn check_binding_creation_material(conversation: &BindingConversation) {
    let (binding, generation, id) = binding_creation_material(conversation);
    assert(generation == conversation.generation); // checks binding_creation_material_rule with binding_conversation_identity_client::check_binding_creation_material in binding_transfer_identity::binding_creation_key_binds_exact_generation_and_conversation
    assert(binding@ == conversation.binding_id@ && id@ == conversation.conversation_id@);
}

pub fn check_binding_creation_namespace(digest: &str) {
    let key = binding_creation_namespace(digest);
    assert(key@ == "binding:"@ + digest@); // checks binding_creation_namespace_rule with binding_conversation_identity_client::check_binding_creation_namespace in binding_transfer_identity::binding_creation_key_binds_exact_generation_and_conversation
}

}
