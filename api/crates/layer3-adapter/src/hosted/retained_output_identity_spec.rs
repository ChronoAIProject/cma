verus! {

// A scoped frame must identify the active conversation with a JSON string.
// The diagnostic names the shape or disagreement that caused the refusal.
pub(super) open spec fn session_id_refusal_rule(id: SessionIdCheck, result: Option<&str>) -> bool {
    &&& (result is None) == (matches!(id, SessionIdCheck::String { matches_session: true }))
    &&& (id is Missing) == (result is Some && result->Some_0@ == "missing"@)
    &&& (id is NonString) == (result is Some && result->Some_0@ == "not_string"@)
    &&& matches!(id, SessionIdCheck::String { matches_session: false })
        == (result is Some && result->Some_0@ == "different"@)
}

}
