//! Preserve the receiver's initial challenge, refusal order and retry window.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_ownership_retry_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryFailure {
    Deadline,
    HttpAuthRefused,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures challenge_headers_observed_rule(challenge, status, observed)))]
pub fn challenge_headers_observed(challenge: bool, status: Option<u16>) -> bool {
    challenge && matches!(status, Some(200..=299))
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures challenge_failure_retry_rule(challenge, failure, status, started, retry)))]
pub fn challenge_failure_retry(
    challenge: bool,
    failure: RetryFailure,
    status: Option<u16>,
    started: bool,
) -> bool {
    if !started || !challenge {
        return false;
    }
    match failure {
        RetryFailure::Deadline => matches!(status, None | Some(200..=299)),
        RetryFailure::HttpAuthRefused => status == Some(403),
        RetryFailure::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengeRefusal {
    ProtocolMismatch,
    LeaseMismatch,
    MalformedNonce,
}

#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures owner_challenge_refusal_rule(protocol, expected_protocol, lease, expected_lease, nonce_parsed, refusal)))]
pub fn owner_challenge_refusal(
    protocol: u32,
    expected_protocol: u32,
    lease: u64,
    expected_lease: u64,
    nonce_parsed: bool,
) -> Option<ChallengeRefusal> {
    if protocol != expected_protocol {
        Some(ChallengeRefusal::ProtocolMismatch)
    } else if lease != expected_lease {
        Some(ChallengeRefusal::LeaseMismatch)
    } else if !nonce_parsed {
        Some(ChallengeRefusal::MalformedNonce)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverExchange<Lease, Authority> {
    Protected(Lease, Authority),
    Unscoped,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures receiver_exchange_rule(lease, authority, names_agent, route)))]
pub fn select_receiver_exchange<Lease, Authority>(
    lease: Option<Lease>,
    authority: Option<Authority>,
    names_agent: bool,
) -> ReceiverExchange<Lease, Authority> {
    match (lease, authority) {
        (Some(lease), Some(authority)) => ReceiverExchange::Protected(lease, authority),
        (None, None) if !names_agent => ReceiverExchange::Unscoped,
        _ => ReceiverExchange::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_attempt_nanos_rule(remaining, result)))]
pub fn receiver_attempt_nanos(remaining: Option<u128>) -> Option<u64> {
    match remaining {
        None => Some(6_000_000_000),
        Some(0) => None,
        Some(nanos) => Some(nanos.min(3_000_000_000u128) as u64),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementFailure {
    MissingRoute,
    HttpAuthRefused,
    HttpRefused,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetirementObservation {
    pub challenge: bool,
    pub reason: RetirementFailure,
    pub status: Option<u16>,
    pub protocol: Option<u32>,
    pub lease_ms: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures retirement_challenge_failure_rule(observation, expanded, connection_failed, eligible)))]
pub fn retirement_challenge_failure(
    observation: RetirementObservation,
    expanded: bool,
    connection_failed: bool,
) -> bool {
    let Some(status) = observation.status else {
        return expanded && connection_failed;
    };
    if !observation.challenge || observation.protocol.is_some() || observation.lease_ms.is_some() {
        return false;
    }
    match observation.reason {
        RetirementFailure::MissingRoute => status == 404,
        RetirementFailure::HttpAuthRefused => expanded && matches!(status, 401 | 403),
        RetirementFailure::HttpRefused => {
            matches!(status, 500..=599) || (expanded && status == 405)
        }
        RetirementFailure::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures retirement_challenge_timeout_rule(expanded, request_started, eligible)))]
pub fn retirement_challenge_timeout(expanded: bool, request_started: bool) -> bool {
    expanded && request_started
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures retirement_challenge_seconds_rule(expanded, seconds)))]
pub fn retirement_challenge_seconds(expanded: bool) -> u64 {
    if expanded { 2 } else { 3 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures retirement_capture_rule(challenge, status, eligible)))]
pub fn retirement_capture_allowed(challenge: bool, status: u16) -> bool {
    challenge && matches!(status, 404 | 500..=599)
}

#[cfg_attr(verus_keep_ghost, verus_spec(evict => ensures revoked_lease_evictable_rule(expected, observed, evict)))]
pub fn revoked_lease_evictable(expected: u64, observed: u64) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(evict => ensures idle_lease_evictable_rule(expected, observed, reference_count, evict)))]
pub fn idle_lease_evictable(expected: u64, observed: u64, reference_count: usize) -> bool {
    expected == observed && reference_count == 1
}
