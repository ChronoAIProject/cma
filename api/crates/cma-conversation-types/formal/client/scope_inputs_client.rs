use cma_conversation_types::sandbox::agent_io::checked::{
    operation_scope_fields, operation_scope_inputs,
};

verus! {

pub fn check_operation_scope_inputs(
    authority: &String,
    replay_principal: &Option<String>,
    agent: &u64,
    kind: u8,
) {
    let (legacy, replay) = operation_scope_inputs(authority, replay_principal, agent, kind);
    let selected = scope_input(replay_principal, &legacy, &replay);
    let ghost correctly_scoped = match selected {
        ScopeInput::Legacy(input) =>
            replay_principal is None && *input.0 == *authority && *input.1 == *agent && input.2 == kind,
        ScopeInput::Principal(input) =>
            replay_principal is Some && input.0@ == "replay-principal-v1"@
                && *input.1 == *replay_principal && *input.2 == *agent && input.3 == kind,
    };
    assert(correctly_scoped); // checks operation_scope_fields with check_operation_scope_inputs in boundary::scopes::scopes_pin_every_operation_in_both_namespaces
}

proof fn replay_scope_label_literal(authority: &String, principal: &Option<String>, agent: &u64) {
    reveal_strlit("replay-principal-v1");
    reveal_strlit("replay-principal-v2");
    let legacy = (authority, agent, 7u8);
    assert(operation_scope_fields(
        authority, principal, agent, 7u8,
        (legacy, ("replay-principal-v1", principal, agent, 7u8)),
    ));
    assert(!operation_scope_fields(
        authority, principal, agent, 7u8,
        (legacy, ("replay-principal-v2", principal, agent, 7u8)),
    ));
}

}
