//! Admission, response and frame qualification for the live relay.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_live_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveReadScope {
    AcquireObserver,
    CheckObservation,
    Refuse,
}

// Rule — Reuse an existing read permit only for its exact admitted Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures live_read_scope_rule(requested, admitted, scope)))]
pub fn live_read_scope(requested: &str, admitted: Option<&str>) -> LiveReadScope {
    match admitted {
        None => LiveReadScope::AcquireObserver,
        Some(agent) if agent == requested => LiveReadScope::CheckObservation,
        Some(_) => LiveReadScope::Refuse,
    }
}

// Rule — The active observation must also name the exact Agent before local subscription.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures live_observation_scope_rule(requested, observed, allowed)))]
pub fn live_observation_scope(requested: &str, observed: Option<&str>) -> bool {
    matches!(observed, Some(agent) if agent == requested)
}

// RFC 9110, section 15.3, and RFC 6585, section 4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_START: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_END: u16 = 300;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_TOO_MANY_REQUESTS: u16 = 429;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePeerReply {
    Accepted,
    Capacity,
    Unavailable,
}

// Rule — A 2xx response opens the stream. HTTP 429 preserves capacity refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures live_peer_reply_rule(status, reply)))]
pub fn live_peer_reply(status: u16) -> LivePeerReply {
    if HTTP_SUCCESS_START <= status && status < HTTP_SUCCESS_END {
        LivePeerReply::Accepted
    } else if status == HTTP_TOO_MANY_REQUESTS {
        LivePeerReply::Capacity
    } else {
        LivePeerReply::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LIVE_CONTROL: &str = "live_control=1";

// Rule — Controls are enabled only by the exact original query bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures live_control_query_rule(query, enabled)))]
pub fn live_control_query(query: Option<&str>) -> bool {
    matches!(query, Some(text) if text == LIVE_CONTROL)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_LIVE_FRAGMENT_BYTES: usize = 16 * 1024;

// Rule — A fragment names the exact owner Agent and carries no more than 16 KiB of delta.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures live_fragment_allowed_rule(fragment_agent, owner_agent, delta_bytes, accepted)))]
pub fn live_fragment_allowed(fragment_agent: &str, owner_agent: &str, delta_bytes: usize) -> bool {
    fragment_agent == owner_agent && delta_bytes <= MAX_LIVE_FRAGMENT_BYTES
}

// Rule — The wire reader and writer reserve one byte for the frame delimiter.
#[cfg_attr(verus_keep_ghost, verus_spec(room => ensures live_frame_room_rule(bytes, limit, room)))]
pub fn live_frame_room(bytes: usize, limit: usize) -> bool {
    bytes < limit
}

// Rule — Retirement must be a terminal control with no fragment or head observation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures live_retirement_shape_rule(fragment, head_changed, offset, chunk_len, valid)))]
pub fn live_retirement_shape(
    fragment: bool,
    head_changed: bool,
    offset: usize,
    chunk_len: usize,
) -> bool {
    !fragment && !head_changed && chunk_len > 0 && offset == chunk_len - 1
}

// Rule — A lag notification carries a positive count and no ordinary frame data.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures live_lag_shape_rule(fragment, head_changed, skipped, valid)))]
pub fn live_lag_shape(fragment: bool, head_changed: bool, skipped: u64) -> bool {
    !fragment && !head_changed && skipped > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LivePeerChunk<T> {
    Data(T),
    End,
    PartialFrame,
    Transport,
    Timeout,
}

// Rule — Preserve the exact chunk, native failures and EOF with or without a partial frame.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures live_peer_chunk_rule(&observed, buffered, &next)))]
pub fn live_peer_chunk<T, TransportError, TimeoutError>(
    observed: Result<Option<Result<T, TransportError>>, TimeoutError>,
    buffered: bool,
) -> LivePeerChunk<T> {
    match observed {
        Err(_) => LivePeerChunk::Timeout,
        Ok(None) if buffered => LivePeerChunk::PartialFrame,
        Ok(None) => LivePeerChunk::End,
        Ok(Some(Err(_))) => LivePeerChunk::Transport,
        Ok(Some(Ok(chunk))) => LivePeerChunk::Data(chunk),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveExit {
    CleanRetirement,
    BufferedRetirement,
    AuthorityUnavailable,
    OwnerUnavailable,
    HeadUnavailable,
    PeerAdmission,
    PeerEof,
    PeerPartialFrame,
    PeerTransport,
    PeerTimeout,
    InvalidFrame,
}

// Rule — Follow the local lane only for the exact resolved local instance.
#[cfg_attr(verus_keep_ghost, verus_spec(local_route => ensures live_owner_is_local_rule(owner, local, local_route)))]
pub fn live_owner_is_local(owner: &str, local: &str) -> bool {
    owner == local
}

// Rule — Retirement is clean only when the retiring subscription has no buffered items.
#[cfg_attr(verus_keep_ghost, verus_spec(exit => ensures live_retirement_exit_rule(empty, exit)))]
pub fn live_retirement_exit(empty: bool) -> LiveExit {
    if empty {
        LiveExit::CleanRetirement
    } else {
        LiveExit::BufferedRetirement
    }
}

// Rule — A clean retirement interrupts the follower. Other exits report a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(interrupt => ensures live_follow_interrupt_rule(exit, interrupt)))]
pub fn live_follow_interrupt(exit: LiveExit) -> bool {
    matches!(exit, LiveExit::CleanRetirement)
}

// Rule — The owner emits retirement control only for a clean exit with exact controls enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(notice => ensures live_retirement_notice_rule(enabled, exit, notice)))]
pub fn live_retirement_notice(enabled: bool, exit: LiveExit) -> bool {
    enabled && matches!(exit, LiveExit::CleanRetirement)
}

// Rule — Deliver the original reply only through the sender taken from admission.
#[cfg_attr(verus_keep_ghost, verus_spec(delivery => ensures live_admission_reply_rule(&sender, &reply, &delivery)))]
pub fn live_admission_reply<Sender, Reply>(
    sender: Option<Sender>,
    reply: Reply,
) -> Option<(Sender, Reply)> {
    match sender {
        Some(sender) => Some((sender, reply)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveLaneObservation<T> {
    Current(T),
    Stale,
    Lagged(u64),
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveLaneAction<T> {
    Publish(T),
    Gap,
    Lagged(u64),
    Stop,
}

// Rule — An ordinary current fragment is always delivered. Loss indicators require controls.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures live_local_delivery_rule(&observation, controls, &action)))]
pub fn live_local_delivery<T>(
    observation: LiveLaneObservation<T>,
    controls: bool,
) -> LiveLaneAction<T> {
    match observation {
        LiveLaneObservation::Current(fragment) => LiveLaneAction::Publish(fragment),
        LiveLaneObservation::Stale if controls => LiveLaneAction::Gap,
        LiveLaneObservation::Lagged(count) if controls => LiveLaneAction::Lagged(count),
        _ => LiveLaneAction::Stop,
    }
}

// Rule — Only an observed deadline at a ready coordinator can renew the peer lease.
#[cfg_attr(verus_keep_ghost, verus_spec(renew => ensures live_renewal_deadline_rule(&deadline, ready, &renew)))]
pub fn live_renewal_deadline<T>(deadline: Option<T>, ready: bool) -> Option<T> {
    if ready {
        deadline
    } else {
        None
    }
}

// Rule — In NDJSON only the ASCII line feed terminates a frame.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures live_frame_delimiter_rule(byte, ends)))]
pub fn live_frame_delimiter(byte: u8) -> bool {
    byte == b'\n'
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LivePeerOpen<T> {
    Response(T),
    Transport,
    Timeout,
}

// Rule — Keep the original peer response separate from transport failure and timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures live_peer_open_rule(&observed, &open)))]
pub fn live_peer_open<T, TransportError, TimeoutError>(
    observed: Result<Result<T, TransportError>, TimeoutError>,
) -> LivePeerOpen<T> {
    match observed {
        Ok(Ok(response)) => LivePeerOpen::Response(response),
        Ok(Err(_)) => LivePeerOpen::Transport,
        Err(_) => LivePeerOpen::Timeout,
    }
}
