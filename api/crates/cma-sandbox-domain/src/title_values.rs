//! Shared retained values for durable Agent titles.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Content-free failures from the durable title boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentTitleStoreError {
    #[cfg_attr(not(verus_keep_ghost), error("agent title record not found"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("agent title record already exists"))]
    Duplicate,
    #[cfg_attr(not(verus_keep_ghost), error("invalid agent title claim"))]
    InvalidClaim,
    #[cfg_attr(not(verus_keep_ghost), error("invalid agent title timestamp"))]
    InvalidTimestamp,
    #[cfg_attr(not(verus_keep_ghost), error("agent log sequence would not be gap-free"))]
    SequenceConflict,
    #[cfg_attr(not(verus_keep_ghost), error("agent log capacity exceeded"))]
    AgentLogCapacityExceeded,
    #[cfg_attr(not(verus_keep_ghost), error("invalid agent title page"))]
    InvalidPage,
    #[cfg_attr(not(verus_keep_ghost), error("agent title store unavailable"))]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error("stored agent title data is not usable"))]
    Corrupt,
}
