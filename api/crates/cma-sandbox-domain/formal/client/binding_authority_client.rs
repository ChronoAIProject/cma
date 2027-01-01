use cma_sandbox_domain::binding::authority_rules::{
    binding_credential_bytes_valid, binding_generation_is_current,
    binding_preparation_is_current, binding_preparation_window_valid, binding_replacement_is_eligible,
    retained_binding_authority_matches,
};
use cma_sandbox_domain::binding::model::{BindingConversation, BindingState, BindingWork, ProviderBinding};
use vstd::prelude::*;

verus! {

pub fn check_binding_generation_submission(current: u64, expected: Option<u64>, guarded: bool) {
    let admitted = binding_generation_is_current(current, expected, guarded);
    assert(admitted && guarded ==> expected == Some(current)); // checks binding_generation_submission_rule with binding_authority_client::check_binding_generation_submission in binding_authority::binding_authority_checks_exact_input_and_time
    let old = binding_generation_is_current(7, None, false);
    let new = binding_generation_is_current(7, None, true);
    let stale = binding_generation_is_current(7, Some(6), false);
    assert(old && !new && !stale);
}

pub fn check_binding_credential_bytes(bytes: &[u8]) {
    let accepted = binding_credential_bytes_valid(bytes);
    assert(accepted ==> 1 <= bytes.len() <= 4096); // checks binding_credential_bytes_rule with binding_authority_client::check_binding_credential_bytes in binding_authority::binding_authority_checks_exact_input_and_time
    let allowed = binding_credential_bytes_valid(&[b'a']);
    let refused = binding_credential_bytes_valid(&[b' ']);
    assert(allowed && !refused);
}

pub fn check_binding_preparation_window(start: i64, end: i64) {
    let accepted = binding_preparation_window_valid(start, end);
    assert(accepted ==> end as int - start as int <= 604800); // checks binding_preparation_window_rule with binding_authority_client::check_binding_preparation_window in binding_authority::binding_authority_checks_exact_input_and_time
    let week = binding_preparation_window_valid(1, 604801);
    let over = binding_preparation_window_valid(1, 604802);
    let reversed = binding_preparation_window_valid(2, 1);
    assert(week && !over && !reversed);
}

pub fn check_binding_preparation_current(start: i64, end: i64, now: i64) {
    let accepted = binding_preparation_is_current(start, end, now);
    assert(accepted ==> now < end); // checks binding_preparation_current_rule with binding_authority_client::check_binding_preparation_current in binding_authority::binding_authority_checks_exact_input_and_time
    let first = binding_preparation_is_current(1, 3, 1);
    let expiry = binding_preparation_is_current(1, 3, 3);
    assert(first && !expiry);
}

pub fn check_binding_replacement_eligibility(
    state: &BindingState, work: BindingWork, agent: bool, previous: bool, environment: bool,
) {
    let allowed = binding_replacement_is_eligible(state, work, agent, previous, environment);
    assert(allowed ==> !agent && !previous && environment); // checks binding_replacement_eligibility_rule with binding_authority_client::check_binding_replacement_eligibility in binding_authority::binding_replacement_requires_idle_settled_original
    assert(allowed ==> work is Idle && (state is Ready || state is Failed));
    let ready = binding_replacement_is_eligible(&BindingState::Ready, BindingWork::Idle, false, false, true);
    assert(ready);
}

pub fn check_retained_binding_authority(
    expected_binding: &ProviderBinding,
    expected_conversation: &BindingConversation,
    binding: &ProviderBinding,
    conversation: &BindingConversation,
) {
    let admitted = retained_binding_authority_matches(expected_binding, expected_conversation, binding, conversation);
    assert(admitted ==> conversation.owner.0@ == binding.owner.0@);
    assert(admitted ==> conversation.state is Ready && conversation.workspace_id.0@ == binding.workspace_id.0@);
    assert(admitted && binding.state is Provisioning ==> binding.work is DeliverCredential);
    assert(admitted ==> binding.revision == expected_binding.revision && conversation.revision == expected_conversation.revision);
    let unchanged = retained_binding_authority_matches(binding, conversation, binding, conversation);
    let ghost eligible = binding.state is Ready && conversation.state is Ready
        && conversation.binding_id@ == binding.binding_id@
        && conversation.generation == binding.generation
        && conversation.owner.0@ == binding.owner.0@
        && conversation.sandbox_id.0@ == binding.sandbox_id.0@
        && conversation.workspace_id.0@ == binding.workspace_id.0@;
    assert(eligible ==> unchanged); // checks retained_binding_authority_rule with binding_authority_client::check_retained_binding_authority in binding_provider_equality::retained_binding_authority_requires_current_records_and_matching_scope
}

}
