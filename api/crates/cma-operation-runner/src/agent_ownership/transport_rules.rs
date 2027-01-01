//! Decide how an authority checks its owner and settles its receivers.

use cma_sandbox_contract::owner_protocol::{OwnershipFailureReason, OwnershipPhase};
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_rules_spec.rs");

/// What a store check says about the owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerCheck<Failure> {
    Current,
    Lost,
    Refused(Failure),
}

/// Which ownership error a failed settlement becomes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementRefusal {
    Unsettled,
    IncompatibleProtocol,
    Stale,
    Invalid,
}

/// Which call settles a receiver that still runs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveSettlement {
    Typed,
    Settle,
    Revoke,
}

/// Rule — A store check confirms the owner only if it succeeds and the authority is still current afterwards.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures owner_check_result(answer, current, end)))]
pub fn owner_check_end<Failure>(answer: Result<(), Failure>, current: bool) -> OwnerCheck<Failure> {
    match answer {
        Err(failure) => OwnerCheck::Refused(failure),
        Ok(()) => {
            if current {
                OwnerCheck::Current
            } else {
                OwnerCheck::Lost
            }
        }
    }
}

/// Rule — A qualification fault reaches only the receiver that it was armed for.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures named_receiver_result(armed, receiver, names)))]
pub fn fault_names_receiver(armed: Option<&str>, receiver: &str) -> bool {
    match armed {
        Some(armed) => armed == receiver,
        None => false,
    }
}

/// Rule — A receiver that ends its authority names the phase that failed, or a dropped confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures revocation_cause_result(failed, cause)))]
pub fn revocation_cause(failed: Option<OwnershipPhase>) -> &'static str {
    match failed {
        None => "confirmation_dropped",
        Some(OwnershipPhase::Challenge) => "receiver_challenge_failed",
        Some(OwnershipPhase::Renew) => "receiver_renew_failed",
        Some(OwnershipPhase::Confirm) => "receiver_confirm_failed",
        Some(OwnershipPhase::Revoke) => "receiver_revoke_failed",
    }
}

/// Rule — A settlement without an answer stays unsettled. A refusal keeps its own kind and is never retried as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures settlement_refusal_result(failure, refusal)))]
pub fn settlement_refusal(failure: ReceiverSettlementFailure) -> SettlementRefusal {
    match failure {
        ReceiverSettlementFailure::Deadline => SettlementRefusal::Unsettled,
        ReceiverSettlementFailure::Unavailable => SettlementRefusal::Unsettled,
        ReceiverSettlementFailure::IncompatibleProtocol => SettlementRefusal::IncompatibleProtocol,
        ReceiverSettlementFailure::AuthorityLost => SettlementRefusal::Stale,
        ReceiverSettlementFailure::Invalid => SettlementRefusal::Invalid,
        ReceiverSettlementFailure::Unclassified => SettlementRefusal::Invalid,
    }
}

/// Rule — Only an unavailable result gives way to the recorded failure of a receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures masked_failure_result(*error, may)))]
pub fn may_mask_a_receiver_failure(error: &OwnershipError) -> bool {
    match error {
        OwnershipError::Unavailable(_) => true,
        OwnershipError::Stale => false,
        OwnershipError::IncompatibleProtocol => false,
        OwnershipError::Invalid(_) => false,
    }
}

/// Rule — With contained failures a receiver settles with a typed outcome. Otherwise it settles only after the local drain and is revoked before it.
#[cfg_attr(verus_keep_ghost, verus_spec(call => ensures live_settlement_result(contained, after_local_drain, call)))]
pub fn live_settlement(contained: bool, after_local_drain: bool) -> LiveSettlement {
    if contained {
        LiveSettlement::Typed
    } else if after_local_drain {
        LiveSettlement::Settle
    } else {
        LiveSettlement::Revoke
    }
}

/// Rule — An ownership error is recorded by its kind. Only the exact deadline text counts as a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures recorded_reason_result(*error, reason)))]
pub fn recorded_reason(error: &OwnershipError) -> OwnershipFailureReason {
    match error {
        OwnershipError::Unavailable(detail) => {
            if detail.as_str() == "ownership operation exceeded its deadline" {
                OwnershipFailureReason::Deadline
            } else {
                OwnershipFailureReason::TransportUnavailable
            }
        }
        OwnershipError::IncompatibleProtocol => OwnershipFailureReason::ProtocolMismatch,
        OwnershipError::Stale => OwnershipFailureReason::AuthorityLost,
        OwnershipError::Invalid(_) => OwnershipFailureReason::AuthorityLost,
    }
}
