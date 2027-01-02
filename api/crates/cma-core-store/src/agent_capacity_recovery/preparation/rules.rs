//! Decide whether a prepared admission is new and whether its log must be staged.
use crate::agent_capacity_recovery::commit_result::RecoveryCommit;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A legacy log needs a preparation slot and none was granted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct NoSlot;

// Rule — Only a committed new admission is used. An earlier admission stays unresolved.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures recovery_fresh_admission_rule(commit, fresh)))]
pub fn fresh_admission<T>(commit: RecoveryCommit<Option<T>>) -> RecoveryCommit<T> {
    match commit {
        RecoveryCommit::Recorded(Some(admitted)) => RecoveryCommit::Recorded(admitted),
        RecoveryCommit::Recorded(None) | RecoveryCommit::Unknown => RecoveryCommit::Unknown,
        RecoveryCommit::KnownAbort => RecoveryCommit::KnownAbort,
    }
}

// Rule — A legacy log is staged with its granted slot or refused. A segmented log is never staged.
#[cfg_attr(verus_keep_ghost, verus_spec(staged => ensures recovery_staging_permit_rule(legacy, permit, staged)))]
pub fn staging_permit<P>(legacy: bool, permit: Option<P>) -> Result<Option<P>, NoSlot> {
    if !legacy {
        return Ok(None);
    }
    match permit {
        Some(permit) => Ok(Some(permit)),
        None => Err(NoSlot),
    }
}
