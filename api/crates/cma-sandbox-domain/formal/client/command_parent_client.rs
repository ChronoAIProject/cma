use cma_sandbox_domain::command_parent::*;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::prelude::*;

verus! {

pub fn binding_command_requires_the_current_provider_conversation() {
    let expected = BindingAdmission { provider_conversation: "c1", binding_authority: "binding:b1", generation: 9, agent_id: "agt_a", subject: "owner" };
    let exact = BindingCommandIdentity { provider_conversation: Some("c1"), authority_id: "binding:b1", grant_revision: Some(9), policy_revision: 1, has_replay_principal: false, agent_id: "agt_a", api_actor_without_delegation: Some("owner"), api_source: true };
    let foreign = BindingCommandIdentity { provider_conversation: Some("c2"), ..exact };
    let stale = BindingCommandIdentity { grant_revision: Some(8), ..exact };
    let person = ResourceOwner::Person { subject: SubjectId("owner".to_owned()) };
    let organization = ResourceOwner::Organization { subject: SubjectId("owner".to_owned()) };
    let current = binding_command_matches(expected, exact, &person, &person);
    let wrong_conversation = binding_command_matches(expected, foreign, &person, &person);
    let wrong_generation = binding_command_matches(expected, stale, &person, &person);
    let wrong_kind = binding_command_matches(expected, exact, &person, &organization);
    proof { reveal_strlit("c1"); reveal_strlit("c2"); }
    assert(current && !wrong_conversation && !wrong_generation && !wrong_kind); // checks binding_command_rule with binding_command_requires_the_current_provider_conversation in continuation_requires_the_bound_parent_and_current_actor
}

pub fn unbound_commands_cannot_use_binding_authority_or_external_events() {
    let ordinary = unbound_command_authority_allowed(&[b'a'], false);
    let reserved = unbound_command_authority_allowed(&[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'], false);
    let external = unbound_command_authority_allowed(&[b'a'], true);
    assert(ordinary && !reserved && !external); // checks unbound_command_authority_rule with unbound_commands_cannot_use_binding_authority_or_external_events in unbound_commands_respect_the_binding_namespace
}

pub fn continuation_requires_the_parent_response_and_actor() {
    let prefix = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':', b'a'];
    let expected = ExpectedCommandParent { command_id: "cmd_a", response_id: "resp_a", fingerprint: "hash", binding_generation: 9 };
    let retained = RetainedCommandParent { command_id: "cmd_a", response_id: Some("resp_a"), fingerprint: "hash", grant_revision: Some(9), authority_id: &prefix, direct_event: true, agent_id: "agt_a" };
    let child = ContinuationChild { agent_id: "agt_a", same_authorization: true, same_owner: true, same_actor: true, api_source: true, plain_append: true };
    let foreign = ContinuationChild { same_actor: false, ..child };
    let missing = RetainedCommandParent { response_id: None, ..retained };
    let exact = continuation_parent_matches(expected, retained, child);
    let actor_changed = continuation_parent_matches(expected, retained, foreign);
    let response_missing = continuation_parent_matches(expected, missing, child);
    assert(exact && !actor_changed && !response_missing); // checks continuation_parent_rule with continuation_requires_the_parent_response_and_actor in continuation_requires_the_bound_parent_and_current_actor
}

} // verus!
