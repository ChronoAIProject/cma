verus! {

pub open spec fn binding_command_owner(owner: &ResourceOwner) -> (bool, Seq<char>) {
    match owner {
        ResourceOwner::Person { subject } => (false, subject.0@),
        ResourceOwner::Organization { subject } => (true, subject.0@),
    }
}

pub open spec fn binding_command_rule(
    expected: &BindingAdmission, command: &BindingCommandIdentity,
    expected_owner: &ResourceOwner, command_owner: &ResourceOwner, result: bool,
) -> bool {
    let conversation = match command.provider_conversation {
        Some(observed) => observed@ == expected.provider_conversation@,
        None => true,
    };
    let route = conversation && expected.agent_id@ == command.agent_id@;
    let revision = command.authority_id@ == expected.binding_authority@
        && (command.grant_revision, command.policy_revision, command.has_replay_principal) == (Some(expected.generation), 1, false);
    let owner = binding_command_owner(expected_owner) == binding_command_owner(command_owner);
    let api = command.api_source
        && (match command.api_actor_without_delegation { Some(actor) => actor@ == expected.subject@, None => false });
    &&& result ==> route && api && owner
    &&& result ==> revision
    &&& route && api && owner && revision ==> result
}

pub open spec fn unbound_command_authority_rule(
    authority: Seq<u8>, has_external_event: bool, allowed: bool,
) -> bool {
    let binding_prefix = seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    allowed == (!binding_prefix.is_prefix_of(authority) && !has_external_event)
}

pub open spec fn continuation_parent_rule(expected: &ExpectedCommandParent, parent: &RetainedCommandParent, child: &ContinuationChild, result: bool) -> bool {
    let receipt = parent.command_id@ == expected.command_id@
        && (match parent.response_id { Some(response) => response@ == expected.response_id@, None => false })
        && parent.fingerprint@ == expected.fingerprint@;
    let binding_prefix = seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let parent_source = parent.direct_event && binding_prefix.is_prefix_of(parent.authority_id@)
        && parent.grant_revision == Some(expected.binding_generation);
    let identity = child.agent_id@ == parent.agent_id@ && child.same_authorization && child.same_owner && child.same_actor;
    let append = child.api_source && child.plain_append;
    &&& result ==> receipt && parent_source
    &&& result ==> identity
    &&& result ==> append
    &&& receipt && parent_source && identity && append ==> result
}

} // verus!
