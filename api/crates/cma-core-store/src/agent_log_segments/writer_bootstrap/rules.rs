//! When a staged evidence generation may be built, renewed and published.
use crate::{
    agent_log_reader_rules::BATCH_ROWS, agent_log_segments::capture_point_context::PointFormat,
};
use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Only a legacy log is staged, and only its unchanged source is published.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires forall |left: &'a V, right: &'a V| #[trigger] equal.requires((left, right)),
        crate::rules::single_answer(equal, (staged, captured)),
    ensures staged_publication_source_rule(format, staged, captured, equal, current),
))]
pub fn staged_source_current<'a, V, F: Fn(&'a V, &'a V) -> bool>(
    format: PointFormat,
    staged: &'a V,
    captured: &'a V,
    equal: F,
) -> bool {
    matches!(format, PointFormat::Legacy) && equal(staged, captured)
}

/// A generation is named after the positive fence of its permit.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures staged_generation_rule(fence, generation)))]
pub fn staged_generation(fence: i64) -> Option<u64> {
    if fence > 0 {
        Some(fence as u64)
    } else {
        None
    }
}

/// The lease is renewed after every 64 source rows, also when they gave no evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(renews => ensures staged_renewal_rule(sequence, renews)))]
pub fn renews_lease(sequence: u64) -> bool {
    sequence % BATCH_ROWS as u64 == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StagedCommit {
    Renewed,
    /// The lease must be read again. The transaction may have been committed.
    Unresolved,
    Abort,
}

/// Only a committed batch renews the lease. An unknown commit is never aborted.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures staged_commit_rule(outcome, settled)))]
pub fn staged_commit<E>(outcome: &CommitResolution<E>) -> StagedCommit {
    match outcome {
        CommitResolution::Committed => StagedCommit::Renewed,
        CommitResolution::Unknown(_) => StagedCommit::Unresolved,
        CommitResolution::Retry(_) | CommitResolution::Failed(_) => StagedCommit::Abort,
    }
}
