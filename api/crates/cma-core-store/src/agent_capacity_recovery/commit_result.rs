//! Select the public recovery outcome from the resolved MongoDB commit.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("commit_result_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryCommit<T> {
    Recorded(T),
    KnownAbort,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_commit_result_rule(resolution, proposed, result)))]
pub fn recovery_commit_result<T, E>(
    resolution: CommitResolution<E>,
    proposed: T,
) -> RecoveryCommit<T> {
    match resolution {
        CommitResolution::Committed => RecoveryCommit::Recorded(proposed),
        CommitResolution::Retry(_) => RecoveryCommit::KnownAbort,
        CommitResolution::Unknown(_) | CommitResolution::Failed(_) => RecoveryCommit::Unknown,
    }
}
