verus! {

pub open spec fn replay_disposition_rule(exact: bool, result: u16) -> bool {
    (exact ==> result == 204) && (!exact ==> result == 409)
}

pub open spec fn audit_identity_scope(
    organization: bool, owner: Option<bool>, web: bool, web_session: bool, result: bool,
) -> bool {
    let scope_valid = if organization { owner == Some(true) } else { owner is None };
    let credential_valid = (web && web_session) || (!web && !web_session);
    result == (scope_valid && credential_valid)
}

pub open spec fn audit_bind_action(actor: Option<&str>, pending: bool, action: BindAction) -> bool {
    match action {
        BindAction::Replay(subject) => same_audit_field(actor, Some(subject)),
        BindAction::Identify => actor is None && pending,
        BindAction::Conflict => actor is None && !pending,
    }
}

pub open spec fn field_text(field: Option<&str>) -> Option<Seq<char>> {
    match field {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn same_audit_field(observed: Option<&str>, expected: Option<&str>) -> bool {
    field_text(observed) == field_text(expected)
}

pub open spec fn audit_replay_fields(
    observed: Seq<Option<&str>>, expected: Seq<Option<&str>>, result: bool,
) -> bool {
    result == (observed.len() == expected.len()
        && forall |i: int| 0 <= i < expected.len() ==> same_audit_field(observed[i], expected[i]))
}

}
