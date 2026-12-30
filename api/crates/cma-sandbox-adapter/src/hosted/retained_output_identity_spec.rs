verus! {

// A scoped frame must identify the active conversation with a JSON string.
// The diagnostic names the shape or disagreement that caused the refusal.
pub open spec fn session_id_refusal_rule(
    id: SessionIdCheck<'_>,
    session: &str,
    result: Option<&str>,
) -> bool {
    let matches_session = match id {
        SessionIdCheck::String(actual) => actual@ == session@,
        _ => false,
    };
    let different_session = match id {
        SessionIdCheck::String(actual) => actual@ != session@,
        _ => false,
    };
    &&& (result is None) == matches_session
    &&& (id is Missing) == (result is Some && result->Some_0@ == "missing"@)
    &&& (id is NonString) == (result is Some && result->Some_0@ == "not_string"@)
    &&& different_session == (result is Some && result->Some_0@ == "different"@)
}

}
