//! Request admission and record selection for shared command observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_command_rules_spec.rs");

// Rule — The complete original response identifier must fit the inclusive byte window.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures response_read_id_rule(id@, allowed)))]
pub fn response_read_id(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= 256
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationCommandBatch<Request> {
    Poll,
    Append(Request),
    Dispatch,
}

// Rule — Request another command only with room, and append only the exact received request.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures observation_command_batch_rule(queued, limit, &observed, &step)
))]
pub fn observation_command_batch<Request, ReceiveError>(
    queued: usize,
    limit: usize,
    observed: Option<Result<Request, ReceiveError>>,
) -> ObservationCommandBatch<Request> {
    if queued >= limit {
        return ObservationCommandBatch::Dispatch;
    }
    match observed {
        None => ObservationCommandBatch::Poll,
        Some(Ok(request)) => ObservationCommandBatch::Append(request),
        Some(Err(_)) => ObservationCommandBatch::Dispatch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationCommandReply<Record, Error> {
    Retained(Result<Record, Error>),
    Missing,
}

// Rule — Forward the exact retained command result. Only absence uses the missing-record response.
#[cfg_attr(verus_keep_ghost, verus_spec(reply =>
    ensures observation_command_reply_rule(&found, &reply)
))]
pub fn observation_command_reply<Record, Error>(
    found: Option<Result<Record, Error>>,
) -> ObservationCommandReply<Record, Error> {
    match found {
        Some(result) => ObservationCommandReply::Retained(result),
        None => ObservationCommandReply::Missing,
    }
}
