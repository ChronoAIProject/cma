//! Interpret retained lease-write results at the renewal and custody boundaries.

use super::lease_operation::LeaseWriteOutcome;
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("renewal_settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RenewalReply<Lease> {
    Validate(Lease),
    Failed(OwnershipError),
    WrongOperation,
}

/// Only a renewal receipt warrants validation. Preserve a failed write's
/// exact error and distinguish a result from a different operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_reply_result(outcome, result)))]
pub fn renewal_reply<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
) -> RenewalReply<Lease> {
    match outcome {
        LeaseWriteOutcome::Renewed(lease) => RenewalReply::Validate(lease),
        LeaseWriteOutcome::RenewalRefused(error)
        | LeaseWriteOutcome::Uncertain(error)
        | LeaseWriteOutcome::NotIssued(error) => RenewalReply::Failed(error),
        LeaseWriteOutcome::Acquired { .. } | LeaseWriteOutcome::ReconciledAcquisition(_) => {
            RenewalReply::WrongOperation
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RenewalJoin<Lease> {
    Settled,
    ReadOwner(OwnershipError),
    Reply(RenewalReply<Lease>),
}

/// A stale refusal or unissued write has settled for custody purposes.
/// An unavailable uncertain write requires an owner read. Other replies
/// carry the ordinary renewal interpretation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_join_result(outcome, result)))]
pub fn renewal_join<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
) -> RenewalJoin<Lease> {
    match outcome {
        LeaseWriteOutcome::RenewalRefused(OwnershipError::Stale)
        | LeaseWriteOutcome::NotIssued(_) => RenewalJoin::Settled,
        LeaseWriteOutcome::Uncertain(error @ OwnershipError::Unavailable(_)) => {
            RenewalJoin::ReadOwner(error)
        }
        outcome => RenewalJoin::Reply(renewal_reply(outcome)),
    }
}

/// Once abort has stopped the task, validate a recorded renewal and
/// propagate only affirmative refusal or uncertainty with a different error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_abort_result(outcome, result)))]
pub fn renewal_abort<Clock, Lease, Token>(
    outcome: Option<LeaseWriteOutcome<Clock, Lease, Token>>,
) -> Result<Option<Lease>, OwnershipError> {
    match outcome {
        Some(LeaseWriteOutcome::Renewed(lease)) => Ok(Some(lease)),
        Some(LeaseWriteOutcome::RenewalRefused(error) | LeaseWriteOutcome::Uncertain(error)) => {
            if matches!(
                error,
                OwnershipError::Unavailable(_) | OwnershipError::Stale
            ) {
                Ok(None)
            } else {
                Err(error)
            }
        }
        _ => Ok(None),
    }
}

/// An empty owner read settles an unavailable write. Return a read error
/// verbatim, or retain the original write error while custody is unresolved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_readback_result(write_error, readback, result)))]
pub fn renewal_readback<Owner>(
    write_error: OwnershipError,
    readback: Option<Result<Option<Owner>, OwnershipError>>,
) -> Result<(), OwnershipError> {
    match readback {
        Some(Ok(None)) => Ok(()),
        Some(Err(error)) => Err(error),
        Some(Ok(Some(_))) | None => Err(write_error),
    }
}
