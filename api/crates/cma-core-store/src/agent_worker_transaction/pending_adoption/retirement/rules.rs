//! Decide when an expired adoption is retired, and what its commit proves.
use crate::agent_worker_transaction::adoption_witness::rules::State;
use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the stored Agent proves about the witness that was read before the transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedSource {
    Unchanged,
    Changed,
    FormatUnreadable,
    SourceUnreadable,
}

// Rule — Only an admitted witness whose lease has ended at both times is retired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_expiry_rule(state, expired, live, result)))]
pub fn retirement_due(state: State, expired: bool, live: bool) -> bool {
    matches!(state, State::Admitted) && expired && !live
}

// Rule — The same witness on an unsegmented log retains its unchanged source; the first unreadable part is named.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_retained_rule(same_witness, segmented, unchanged, result)))]
pub fn retained_source(
    same_witness: bool,
    segmented: Option<bool>,
    unchanged: Option<bool>,
) -> RetainedSource {
    if !same_witness {
        return RetainedSource::Changed;
    }
    match (segmented, unchanged) {
        (None, _) => RetainedSource::FormatUnreadable,
        (Some(true), _) => RetainedSource::Changed,
        (Some(false), None) => RetainedSource::SourceUnreadable,
        (Some(false), Some(true)) => RetainedSource::Unchanged,
        (Some(false), Some(false)) => RetainedSource::Changed,
    }
}

// Rule — A stored receipt refuses the retirement of its publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_receipt_rule(receipt, result)))]
pub fn unpublished<R>(receipt: Option<R>) -> bool {
    receipt.is_none()
}

// Rule — The write names the revision, the sequence and the lease fence, each as the same stored number.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_position_rule(revision, last_seq, fence, result)))]
pub fn retired_position(
    revision: u64,
    last_seq: u64,
    fence: Option<u64>,
) -> Option<(i64, i64, i64)> {
    const MAX: u64 = i64::MAX as u64;
    match fence {
        Some(fence) if revision <= MAX && last_seq <= MAX && fence <= MAX => {
            Some((revision as i64, last_seq as i64, fence as i64))
        }
        _ => None,
    }
}

// Rule — Only a written retirement is committed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_settlement_rule(retired, result)))]
pub fn retirement_written(retired: Option<bool>) -> bool {
    matches!(retired, Some(true))
}

// Rule — A commit proves the retirement, a known abort proves none, and every other result proves nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_commit_rule(resolution, result)))]
pub fn retired_by<E>(resolution: CommitResolution<E>) -> Option<bool> {
    match resolution {
        CommitResolution::Committed => Some(true),
        CommitResolution::Retry(_) => Some(false),
        CommitResolution::Unknown(_) | CommitResolution::Failed(_) => None,
    }
}
