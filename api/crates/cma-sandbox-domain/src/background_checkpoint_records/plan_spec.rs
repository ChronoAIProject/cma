use cma_runtime_wire::home_request_equality::home_request_equal;
use crate::runtime_binding::exact_runtime_binding_fields;

verus! {

pub open spec fn checkpoint_conversation_fields(conversation: &HomeSnapshotConversationIdentity)
    -> (Seq<char>, Seq<char>)
{
    (conversation.agent_id@, conversation.conversation_id@)
}

pub open spec fn background_checkpoint_plan_equality_rule<Request: RetainedHomeRequest>(
    left: &SandboxBackgroundCheckpointPlan<Request>,
    right: &SandboxBackgroundCheckpointPlan<Request>,
    equal: bool,
) -> bool {
    equal == (home_request_equal(&left.snapshot, &right.snapshot)
        && exact_runtime_binding_fields(&left.runtime) == exact_runtime_binding_fields(&right.runtime)
        && left.image@ == right.image@
        && left.conversations@.len() == right.conversations@.len()
        && forall |i: int| 0 <= i < left.conversations@.len() ==>
            #[trigger] checkpoint_conversation_fields(&left.conversations@[i])
                == checkpoint_conversation_fields(&right.conversations@[i]))
}

} // verus!
