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

/// Before replacing an active reader, the same Runtime journal must cover
/// the committed cursor. An ACK digest at that cursor must agree when present.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures retained_control_output_rule(expected_stream, committed, digest, observed_stream, acknowledged, observed, acknowledged_digest, accepted)
))]
pub fn retained_control_output_covers(
    expected_stream: Option<&str>,
    committed: u64,
    digest: Option<&str>,
    observed_stream: &str,
    acknowledged: u64,
    observed: u64,
    acknowledged_digest: Option<&str>,
) -> bool {
    let same_stream = match expected_stream {
        Some(stream) => stream == observed_stream,
        None => committed == 0,
    };
    if !same_stream || acknowledged > committed || observed < committed {
        return false;
    }
    match acknowledged_digest {
        Some(ack) if acknowledged == committed => Some(ack) == digest,
        _ => true,
    }
}
