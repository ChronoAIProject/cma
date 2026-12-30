//! Exact identity decisions at the ownership record boundary.

use cma_sandbox_domain::ownership::PROTOCOL_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerRecordRefusal {
    InvalidIdentity,
    IncompatibleProtocol,
}

/// Rule — A stored owner must name an instance and have a positive epoch. An invalid identity takes precedence over protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_owner_identity_result(instance, epoch, protocol, result)))]
pub fn stored_owner_identity(
    instance: &str,
    epoch: u64,
    protocol: u32,
) -> Result<(), OwnerRecordRefusal> {
    if epoch == 0 || instance.is_empty() {
        Err(OwnerRecordRefusal::InvalidIdentity)
    } else if protocol != PROTOCOL_VERSION {
        Err(OwnerRecordRefusal::IncompatibleProtocol)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerFenceRefusal {
    IncompatibleProtocol,
    Stale,
    EpochOutOfRange,
}

/// Rule — Fence the supplied positive BSON-signed epoch only on the current protocol. Protocol refusal precedes epoch refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_fence_epoch_result(protocol, epoch, result)))]
pub fn owner_fence_epoch(protocol: u32, epoch: u64) -> Result<i64, OwnerFenceRefusal> {
    if protocol != PROTOCOL_VERSION {
        Err(OwnerFenceRefusal::IncompatibleProtocol)
    } else if epoch == 0 {
        Err(OwnerFenceRefusal::Stale)
    } else if epoch > i64::MAX as u64 {
        Err(OwnerFenceRefusal::EpochOutOfRange)
    } else {
        Ok(epoch as i64)
    }
}
