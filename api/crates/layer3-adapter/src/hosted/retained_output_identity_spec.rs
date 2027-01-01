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


pub open spec fn retained_control_output_rule(
    expected_stream: Option<&str>,
    committed: u64,
    digest: Option<&str>,
    observed_stream: &str,
    acknowledged: u64,
    observed: u64,
    acknowledged_digest: Option<&str>,
    accepted: bool,
) -> bool {
    let same_stream = match expected_stream {
        Some(stream) => stream@ =~= observed_stream@,
        None => committed == 0,
    };
    accepted == (same_stream
        && acknowledged <= committed <= observed
        && (acknowledged != committed || acknowledged_digest is None
            || (digest is Some && acknowledged_digest->Some_0@ =~= digest->Some_0@)))
}
}
