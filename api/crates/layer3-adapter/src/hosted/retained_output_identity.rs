//! Classify the session ID on a scoped retained-output frame.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_output_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum SessionIdCheck {
    Missing,
    NonString,
    String { matches_session: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_id_refusal_rule(id, result)))]
pub(super) fn session_id_refusal(id: SessionIdCheck) -> Option<&'static str> {
    match id {
        SessionIdCheck::Missing => Some("missing"),
        SessionIdCheck::NonString => Some("not_string"),
        SessionIdCheck::String { matches_session } => {
            if matches_session {
                None
            } else {
                Some("different")
            }
        }
    }
}
