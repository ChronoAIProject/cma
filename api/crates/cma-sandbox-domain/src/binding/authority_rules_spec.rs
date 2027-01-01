use super::conversation_identity::binding_conversation_equality_rule;
use super::model_identity::provider_binding_equality_rule;

verus! {

pub open spec fn binding_generation_submission_rule(
    current: u64, expected: Option<u64>, guarded: bool, accepted: bool,
) -> bool {
    accepted == (expected == Some(current) || (!guarded && expected is None))
}

pub open spec fn binding_credential_bytes_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted == (1 <= bytes.len() <= 4096
        && forall|i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes[i];
            byte > 32 && byte != 127
        })
}

pub open spec fn binding_preparation_window_rule(start: i64, end: i64, accepted: bool) -> bool {
    let duration = end as int - start as int;
    accepted == (start > 0 && 1 <= duration <= 604800)
}

pub open spec fn binding_preparation_current_rule(start: i64, end: i64, now: i64, accepted: bool) -> bool {
    accepted == (start <= now < end)
}

pub open spec fn binding_replacement_eligibility_rule(
    state: &BindingState, work: BindingWork, has_existing_agent: bool,
    has_previous: bool, has_environment: bool, allowed: bool,
) -> bool {
    let settled = match state {
        BindingState::Provisioning | BindingState::Retired => false,
        BindingState::Ready | BindingState::Failed { .. } => true,
    };
    allowed == (settled && work is Idle && !has_existing_agent && !has_previous && has_environment)
}

pub open spec fn retained_binding_authority_rule(
    expected_binding: &ProviderBinding,
    expected_conversation: &BindingConversation,
    binding: &ProviderBinding,
    conversation: &BindingConversation,
    accepted: bool,
) -> bool {
    let retained = provider_binding_equality_rule(binding, expected_binding, true)
        && binding_conversation_equality_rule(conversation, expected_conversation, true);
    let ready = (binding.state is Ready
        || binding.state is Provisioning && binding.work is DeliverCredential)
        && conversation.state is Ready;
    let scope = (binding.binding_id@, binding.generation, binding.owner.0@, binding.sandbox_id.0@, binding.workspace_id.0@)
        == (conversation.binding_id@, conversation.generation, conversation.owner.0@, conversation.sandbox_id.0@, conversation.workspace_id.0@);
    accepted == (retained && ready && scope)
}

}
