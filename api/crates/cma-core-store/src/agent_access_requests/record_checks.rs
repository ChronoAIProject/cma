#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_checks_spec.rs");

/// A stored document's envelope names the same request as its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures request_envelope_identity(envelope_id, record_id, matches)))]
pub fn envelope_matches(envelope_id: Option<&str>, record_id: &str) -> bool {
    match envelope_id {
        Some(id) => id == record_id,
        None => false,
    }
}

/// A retained connection binding refers to the request's Sandbox and scope.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures connection_binding_identity(request_sandbox, expected_revision, connection_present, binding, matches)))]
pub fn binding_matches(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
) -> bool {
    match binding {
        None => true,
        Some((sandbox, revision)) => {
            connection_present && sandbox == request_sandbox && expected_revision == Some(revision)
        }
    }
}
