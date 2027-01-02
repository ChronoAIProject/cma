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


pub open spec fn output_strings_equal(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a@ =~= b@,
        _ => false,
    }
}

pub open spec fn retained_control_output_rule(
    initial: (Option<&str>, u64, Option<&str>),
    current: (Option<&str>, u64, Option<&str>),
    stream: &str,
    acknowledged: u64,
    observed: u64,
    acknowledged_digest: Option<&str>,
    accepted: bool,
) -> bool {
    accepted == (
        initial.1 <= current.1 && initial.1 <= observed && acknowledged <= current.1 && acknowledged <= observed
        && (initial.0 is None || initial.0->Some_0@ =~= stream@)
        && (current.0 is None || current.0->Some_0@ =~= stream@)
        && (initial.1 != current.1 || output_strings_equal(initial.2, current.2))
        && (acknowledged != initial.1 || acknowledged_digest is None || output_strings_equal(acknowledged_digest, initial.2))
        && (acknowledged != current.1 || acknowledged_digest is None || output_strings_equal(acknowledged_digest, current.2))
    )
}

pub open spec fn retained_control_approval_rule(expected: Option<&str>, native: Option<&str>, matches: bool) -> bool {
    matches == (expected is None || output_strings_equal(expected, native))
}

pub open spec fn retained_ready_rule(
    nonzero_stream: bool, same_stream: bool, acknowledged: u64, retained: u64, observed: u64,
    has_digest: bool, valid_digest: bool, valid: bool,
) -> bool {
    valid == (nonzero_stream && same_stream && acknowledged + 1 == retained && acknowledged <= observed
        && (if acknowledged == 0 { !has_digest } else { valid_digest }))
}

pub open spec fn retained_recovery_error_rule<E>(
    failure: RetainedFailure, identity_conflict: E, unavailable: E, result: E,
) -> bool {
    &&& (failure is OperationIdentityConflict ==> result == identity_conflict)
    &&& (!(failure is OperationIdentityConflict) ==> result == unavailable)
}
}
