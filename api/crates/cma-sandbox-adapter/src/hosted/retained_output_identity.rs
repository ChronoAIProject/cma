//! Classify the session ID on a scoped retained-output frame.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_output_identity_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionIdCheck<'a> {
    Missing,
    NonString,
    String(&'a str),
}

// Rule — Accept only a string ID equal to the active session and label the exact refusal otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_id_refusal_rule(id, session, result)))]
pub fn session_id_refusal(id: SessionIdCheck<'_>, session: &str) -> Option<&'static str> {
    match id {
        SessionIdCheck::Missing => Some("missing"),
        SessionIdCheck::NonString => Some("not_string"),
        SessionIdCheck::String(id) => {
            if id == session {
                None
            } else {
                Some("different")
            }
        }
    }
}
