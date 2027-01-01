#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("classification_spec.rs");

use super::ReceiverSettlementFailure as Failure;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoObservation {
    Timeout,
    Refused,
    Reset,
    Aborted,
    NetworkUnreachable,
    HostUnreachable,
    BrokenPipe,
    UnexpectedEof,
    Other,
}

// Rule — A timeout or an unavailable transport is retained at the first classified cause.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures settlement_io_rule(observation, failure),
))]
pub fn io_failure(observation: IoObservation) -> Option<Failure> {
    match observation {
        IoObservation::Timeout => Some(Failure::Deadline),
        IoObservation::Refused
        | IoObservation::Reset
        | IoObservation::Aborted
        | IoObservation::NetworkUnreachable
        | IoObservation::HostUnreachable
        | IoObservation::BrokenPipe
        | IoObservation::UnexpectedEof => Some(Failure::Unavailable),
        IoObservation::Other => None,
    }
}

// Rule — A timeout observed on the HTTP request is final before inspecting its source chain.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures reqwest_timeout_rule(timed_out, failure)))]
pub fn reqwest_observation(timed_out: bool) -> Option<Failure> {
    if timed_out {
        Some(Failure::Deadline)
    } else {
        None
    }
}

// Rule — Malformed or locally invalid exchanges precede timeouts and transport loss.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures settlement_hyper_rule(parse, user, timeout, closed, incomplete, failure),
))]
pub fn hyper_observation(
    parse: bool,
    user: bool,
    timeout: bool,
    closed: bool,
    incomplete: bool,
) -> Option<Failure> {
    if parse || user {
        Some(Failure::Invalid)
    } else if timeout {
        Some(Failure::Deadline)
    } else if closed || incomplete {
        Some(Failure::Unavailable)
    } else {
        None
    }
}

// Rule — Preserve the exact response class without treating every server refusal as transient.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures settlement_status_rule(status, failure),
))]
pub fn kube_status_failure(status: u16) -> Failure {
    // RFC 9110 §§15.5 and 15.6 and RFC 6585 §4 define these HTTP status codes.
    match status {
        408 | 504 => Failure::Deadline,
        429 | 502 | 503 => Failure::Unavailable,
        400 | 401 | 403 | 405 | 409 | 422 => Failure::Invalid,
        _ => Failure::Unclassified,
    }
}

// Rule — Only terminal evidence may acquire the single settlement slot.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    ensures settlement_terminal_rule(failure, retained),
))]
pub fn terminal_evidence(failure: Failure) -> Option<Failure> {
    if failure.is_transient() {
        None
    } else {
        Some(failure)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KubeObservation {
    Status(u16),
    InvalidRequest,
    IncompatibleUpgrade,
}

// Rule — Preserve an observed API code or the exact local invalid-request or upgrade category.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures settlement_kube_rule(observation, failure),
))]
pub fn kube_observation(observation: KubeObservation) -> Failure {
    match observation {
        KubeObservation::Status(status) => kube_status_failure(status),
        KubeObservation::InvalidRequest => Failure::Invalid,
        KubeObservation::IncompatibleUpgrade => Failure::IncompatibleProtocol,
    }
}
