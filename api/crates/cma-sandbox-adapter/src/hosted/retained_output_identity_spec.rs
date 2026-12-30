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

pub open spec fn retained_output_position_rule(
    stream: u128,
    expected_stream: u128,
    cursor: u64,
    previous: Option<u64>,
    allowed: bool,
) -> bool {
    let next = previous is None || (cursor as int) == (previous->Some_0 as int) + 1;
    (allowed ==> stream == expected_stream && cursor > 0 && next)
        && (stream == expected_stream && cursor > 0 && next ==> allowed)
}

pub open spec fn acknowledged_output_progress_rule(
    current: u64,
    receipt: u64,
    next: Option<u64>,
) -> bool {
    &&& ((next is None) <==> receipt <= current)
    &&& (next is Some ==> next->Some_0 == receipt)
}

}
