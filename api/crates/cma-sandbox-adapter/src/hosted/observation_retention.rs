//! Select and weigh a borrowed retained observation before its caller reserves storage.
use serde_json::Value;

use super::acp_observations::{observation, BorrowedObservation};
use super::observation_policy::{hosted_observation_frame, hosted_observation_storage};

// formal: blocked — Extract the caller's exact borrowed session update before decoding. | Serde JSON Value | Pass the original method, typed session and update to hosted_observation_frame. | hosted_observation::retained_frame_uses_the_original_session_update
pub fn retained_observation(frame: &Value) -> Option<BorrowedObservation<'_>> {
    let params = frame.get("params");
    let update = hosted_observation_frame(
        frame.get("method").and_then(Value::as_str),
        params
            .and_then(|params| params.get("sessionId"))
            .and_then(Value::as_str),
        params.and_then(|params| params.get("update")),
    )?;
    observation(update)
}

// formal: core — Add the original stored string lengths to the caller's accounting base. | hosted::observation_policy::hosted_observation_storage
pub fn observation_weight(value: &BorrowedObservation<'_>, base: usize) -> Option<usize> {
    let lengths = match value {
        BorrowedObservation::Metadata {
            directory,
            description,
            input,
            ..
        } => (
            directory.map_or(0, str::len),
            description.map_or(0, str::len),
            input.map_or(0, |(text, _)| text.len()),
        ),
        BorrowedObservation::Usage { required, .. } => (required.turn.len(), 0, 0),
    };
    hosted_observation_storage(base, lengths)
}
