//! Reply and owner decisions for the shared observation relay.

use crate::file_write::route_literal;
use crate::ownership::{exact_owner, OwnerStamp};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_custody_policy_spec.rs");

// Rule — A supplied read peer proof qualifies only when there is one header value.
#[cfg_attr(verus_keep_ghost, verus_spec(single => ensures observation_single_proof_rule(count, single)))]
pub fn observation_single_proof(count: usize) -> bool {
    count == 1
}

// Rule — A peer continues only with the exact selected owner at the current instance.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures observation_peer_owner_rule(selected, peer, instance, current)))]
pub fn observation_peer_owner(
    selected: OwnerStamp<'_>,
    peer: OwnerStamp<'_>,
    instance: &str,
) -> bool {
    exact_owner(selected, Some(peer)) && selected.1 == instance
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationLookupError {
    MemberUnavailable,
    Dependency,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationLookup<T> {
    Destination(T),
    Durable,
    MemberUnavailable,
    Unavailable,
    Deadline,
}

// Rule — Retain a successful observation. A qualifying snapshot absorbs either failure before the exact refusal is selected.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures observation_lookup_rule(&observed, snapshot, &outcome)))]
pub fn observation_lookup<T, Timeout>(
    observed: Result<Result<T, ObservationLookupError>, Timeout>,
    snapshot: bool,
) -> ObservationLookup<T> {
    match observed {
        Ok(Ok(destination)) => ObservationLookup::Destination(destination),
        _ if snapshot => ObservationLookup::Durable,
        Ok(Err(ObservationLookupError::MemberUnavailable)) => ObservationLookup::MemberUnavailable,
        Ok(Err(ObservationLookupError::Dependency)) => ObservationLookup::Unavailable,
        Err(_) => ObservationLookup::Deadline,
    }
}

// RFC 9110, section 15.6.4, Service Unavailable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SERVICE_UNAVAILABLE: u16 = 503;

// Rule — Only the original unavailable problem response may need durable snapshot fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures observation_peer_problem_rule(status, content_type, check)))]
pub fn observation_peer_problem(status: u16, content_type: Option<&[u8]>) -> bool {
    status == SERVICE_UNAVAILABLE
        && matches!(content_type, Some(kind)
            if kind.len() == "application/problem+json".as_bytes().len()
                && route_literal(kind, "application/problem+json".as_bytes(), 0))
}

// Rule — The original owner-unavailable code alone reroutes the durable read.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback => ensures observation_durable_problem_rule(code, fallback)))]
pub fn observation_durable_problem(code: Option<&str>) -> bool {
    matches!(code, Some(value) if value == "agent_owner_unavailable")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationCapacity<T> {
    Reserved(T),
    Durable,
    Refuse,
}

// Rule — Keep the reserved observer. Only ordinary approval fallback can continue after a failed reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures observation_capacity_rule(&reservation, control_fallback, &outcome)))]
pub fn observation_capacity<T, Error>(
    reservation: Result<T, Error>,
    control_fallback: bool,
) -> ObservationCapacity<T> {
    match reservation {
        Ok(permit) => ObservationCapacity::Reserved(permit),
        Err(_) if control_fallback => ObservationCapacity::Durable,
        Err(_) => ObservationCapacity::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationFallback {
    Snapshot,
    Control,
    None,
}

// Rule — When remote fallback is allowed, the snapshot path takes precedence over an approval reply.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback => ensures observation_remote_fallback_rule(snapshot, control, fallback)))]
pub fn observation_remote_fallback(snapshot: bool, control: bool) -> ObservationFallback {
    if snapshot {
        ObservationFallback::Snapshot
    } else if control {
        ObservationFallback::Control
    } else {
        ObservationFallback::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationRead {
    Public,
    Peer,
}

// Rule — An already verified peer uses the read-only observation lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures observation_read_source_rule(&peer, read)))]
pub fn observation_read_source<T>(peer: Option<T>) -> ObservationRead {
    if peer.is_some() {
        ObservationRead::Peer
    } else {
        ObservationRead::Public
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationDelivery {
    Local,
    RefusePeer,
    Forward,
}

// Rule — A locally held read can be served. Only a public request can be sent onward.
#[cfg_attr(verus_keep_ghost, verus_spec(delivery => ensures observation_delivery_rule(owner, instance, source, delivery)))]
pub fn observation_delivery(
    owner: &str,
    instance: &str,
    source: ObservationRead,
) -> ObservationDelivery {
    if owner == instance {
        ObservationDelivery::Local
    } else if matches!(source, ObservationRead::Peer) {
        ObservationDelivery::RefusePeer
    } else {
        ObservationDelivery::Forward
    }
}

// Rule — Use the admission envelope only when the qualified peer requested it.
#[cfg_attr(verus_keep_ghost, verus_spec(envelope => ensures observation_owner_envelope_rule(requested, envelope)))]
pub fn observation_owner_envelope(requested: Option<bool>) -> bool {
    matches!(requested, Some(true))
}

// Rule — Read the approval only for a request without a peer proof.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback =>
    requires !peer_proof ==> approve.requires(()),
    ensures observation_control_fallback_rule(peer_proof, approve, fallback)
))]
pub fn observation_control_fallback(peer_proof: bool, approve: impl FnOnce() -> bool) -> bool {
    !peer_proof && approve()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationPublicReplay {
    Finite,
    PersonalSubmit,
    Observe,
}

// Rule — Peers use their read lookup. Public finite replay precedes personal submission.
#[cfg_attr(verus_keep_ghost, verus_spec(replay =>
    requires
        source is Public ==> read_finite.requires(()),
        observation_check_personal(source, read_finite) ==> read_personal.requires(()),
    ensures observation_public_replay_rule(source, read_finite, read_personal, replay)
))]
pub fn observation_public_replay(
    source: ObservationRead,
    read_finite: impl FnOnce() -> bool,
    read_personal: impl FnOnce() -> bool,
) -> ObservationPublicReplay {
    if !matches!(source, ObservationRead::Public) {
        return ObservationPublicReplay::Observe;
    }
    if read_finite() {
        return ObservationPublicReplay::Finite;
    }
    if read_personal() {
        ObservationPublicReplay::PersonalSubmit
    } else {
        ObservationPublicReplay::Observe
    }
}
