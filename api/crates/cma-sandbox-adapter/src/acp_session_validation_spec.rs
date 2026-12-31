use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn acp_control_character(value: char) -> bool {
    0 <= value as int <= 31 || 127 <= value as int <= 159
}

pub open spec fn acp_session_identity_rule(session: &str, result: Result<(), Refusal>) -> bool {
    let accepted = 1 <= session.spec_bytes().len() <= 1_024
        && (forall |i: int| 0 <= i < session@.len() ==> !acp_control_character(#[trigger] session@[i]));
    (result == Ok(())) == accepted && (!accepted ==> result == Err(Refusal::Invalid))
}

pub open spec fn acp_session_projection_rule(
    session: Option<&str>, bounded: bool, result: Result<&str, Refusal>,
) -> bool {
    match session {
        None => result == Err(Refusal::Missing),
        Some(session) if !bounded => result == Ok(session),
        Some(session) => match result {
            Ok(accepted) => accepted@ == session@ && acp_session_identity_rule(session, Ok(())),
            Err(refusal) => acp_session_identity_rule(session, Err(refusal)),
        },
    }
}

}
