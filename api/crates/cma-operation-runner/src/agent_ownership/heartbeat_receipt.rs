//! Interpret the observed result of one legacy membership heartbeat.

use super::HeartbeatError;
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("heartbeat_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyHeartbeatReply<Sample> {
    Confirmed(Sample),
    TimedOut,
    Unavailable(OwnershipError),
    Refused(OwnershipError),
}

/// Preserve a confirmed sample. Both timer boundaries use the timeout path.
/// A Store error can take the transient path only when it is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_heartbeat_reply_result(receipt, result)))]
pub fn legacy_heartbeat_reply<Sample>(
    receipt: Option<Result<Sample, HeartbeatError>>,
) -> LegacyHeartbeatReply<Sample> {
    match receipt {
        Some(Ok(sample)) => LegacyHeartbeatReply::Confirmed(sample),
        None | Some(Err(HeartbeatError::Deadline)) => LegacyHeartbeatReply::TimedOut,
        Some(Err(HeartbeatError::Store(error @ OwnershipError::Unavailable(_)))) => {
            LegacyHeartbeatReply::Unavailable(error)
        }
        Some(Err(HeartbeatError::Store(error))) => LegacyHeartbeatReply::Refused(error),
    }
}
