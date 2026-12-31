use super::transfer_identity::{transfer_receipt_identity, transfer_request_identity};

verus! {

pub open spec fn retained_conversation_ids(value: &BindingConversation)
    -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>)
{
    (value.binding_id@, value.conversation_id@, value.owner.0@,
     value.sandbox_id.0@, value.workspace_id.0@, value.agent_id.0@, value.worktree_id.0@)
}

pub open spec fn retained_conversation_stamp(value: &BindingConversation)
    -> (BindingConversationState, Seq<char>, Seq<char>, u64, u64, bool)
{
    (value.state, value.created_at@, value.updated_at@, value.generation, value.revision, value.borrowed)
}

pub open spec fn binding_conversation_equality_rule(
    left: &BindingConversation, right: &BindingConversation, equal: bool,
) -> bool {
    let transfer = match (&left.profile_transfer, &right.profile_transfer) {
        (None, None) => true,
        (Some(a), Some(b)) => transfer_request_identity(&a.request) == transfer_request_identity(&b.request)
            && transfer_receipt_identity(a) == transfer_receipt_identity(b),
        _ => false,
    };
    equal == (retained_conversation_ids(left) == retained_conversation_ids(right)
        && retained_conversation_stamp(left) == retained_conversation_stamp(right) && transfer)
}

pub open spec fn binding_creation_material_rule(
    conversation: &BindingConversation, material: (&String, u64, &String),
) -> bool {
    (material.0@, material.1, material.2@)
        == (conversation.binding_id@, conversation.generation, conversation.conversation_id@)
}

pub open spec fn binding_creation_namespace_rule(digest: &str, key: &String) -> bool {
    key@ == "binding:"@ + digest@
}

}
