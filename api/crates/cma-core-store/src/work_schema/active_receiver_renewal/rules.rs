//! Qualify the live receiver's exact epoch, renewal deadline and write observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiverEpoch {
    Unowned,
    Stored(i64),
    OutOfRange,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiverWrite {
    Matched(u64),
    Failed(RenewalFailure),
}

/// The driver's class of a failed renewal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenewalFailure {
    WriteError,
    CommandError,
    NoServerSelected,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiverRenewal {
    Applied,
    Lost,
    ReadBack,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVE_RECEIVER_GRANT_MS: i64 = 3_000;

#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures receiver_epoch_rule(requested, epoch)))]
pub fn receiver_epoch(requested: u64) -> ReceiverEpoch {
    if requested == 0 {
        ReceiverEpoch::Unowned
    } else if requested > i64::MAX as u64 {
        ReceiverEpoch::OutOfRange
    } else {
        ReceiverEpoch::Stored(requested as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures receiver_deadline_rule(server_now, deadline)))]
pub fn renewal_deadline(server_now: i64) -> Option<i64> {
    server_now.checked_add(ACTIVE_RECEIVER_GRANT_MS)
}

/// The server refused the write, or no server received it: the renewal is lost. After any other
/// error it may have applied, so the grant is read back.
#[cfg_attr(verus_keep_ghost, verus_spec(renewal => ensures receiver_write_rule(write, renewal)))]
pub fn receiver_write(write: ReceiverWrite) -> ReceiverRenewal {
    match write {
        ReceiverWrite::Matched(1) => ReceiverRenewal::Applied,
        ReceiverWrite::Failed(RenewalFailure::Other) => ReceiverRenewal::ReadBack,
        ReceiverWrite::Matched(_) | ReceiverWrite::Failed(_) => ReceiverRenewal::Lost,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures receiver_readback_rule(epoch, fence, previous, requested, observed_epoch, observed_fence, expiry, valid)))]
pub fn renew_readback_proves_applied(
    epoch: u64,
    fence: u64,
    previous: i64,
    requested: i64,
    observed_epoch: u64,
    observed_fence: u64,
    expiry: i64,
) -> bool {
    observed_epoch == epoch && observed_fence == fence && expiry > previous && expiry >= requested
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures receiver_revision_rule(credential_delivery, fields)))]
pub fn receiver_revision_fields(credential_delivery: bool) -> Option<(&'static str, &'static str)> {
    if credential_delivery {
        Some(("$active_credential_receiver.revision", "$revision"))
    } else {
        None
    }
}

/// One candidate for the new expiry of a grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExpiryTerm {
    Stored,
    Requested(i64),
    ServerNowPlus(i64),
}

/// Rule — The new expiry is the latest of the stored one, the requested one and the server time plus the grant interval.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures receiver_expiry_rule(requested, terms)))]
pub fn expiry_terms(requested: i64) -> (ExpiryTerm, ExpiryTerm, ExpiryTerm) {
    (
        ExpiryTerm::Stored,
        ExpiryTerm::Requested(requested),
        ExpiryTerm::ServerNowPlus(ACTIVE_RECEIVER_GRANT_MS),
    )
}
