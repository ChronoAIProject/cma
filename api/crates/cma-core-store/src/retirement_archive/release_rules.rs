//! What the release of an archive does next.

use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::rules::CommitObservation;
#[cfg(verus_keep_ghost)]
include!("release_rules_spec.rs");

// Rule — A row without an archive is a source only for the exact bytes and revision of the request, while it retires. Each pair is the stored and the wanted value.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures archive_source_open_rule(digests, revisions, status, gated, open)))]
pub fn archive_source_open(
    digests: (&str, &str),
    revisions: (u64, u64),
    status: SandboxStatus,
    gated: bool,
) -> bool {
    digests.0 == digests.1
        && revisions.0 == revisions.1
        && matches!(status, SandboxStatus::Retiring)
        && !gated
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveEvidenceNext {
    Kept,
    Write,
    Refuse,
}

// Rule — Evidence is written once. The same kept bytes are accepted, and other ones are never replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures archive_evidence_next_rule(kept, tried, next)))]
pub fn archive_evidence_next(kept: Option<bool>, tried: bool) -> ArchiveEvidenceNext {
    match kept {
        Some(true) => ArchiveEvidenceNext::Kept,
        Some(false) => ArchiveEvidenceNext::Refuse,
        None => {
            if tried {
                ArchiveEvidenceNext::Refuse
            } else {
                ArchiveEvidenceNext::Write
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveReleaseNext {
    /// The same receipt is kept from a time without kept evidence.
    Replay,
    /// The same receipt is kept. Its evidence must still prove it.
    ProveReplay,
    /// No receipt is kept. Prove this one and release.
    Release,
    Refuse,
}

// Rule — A kept receipt is never replaced. The same one is a replay, and only an archive without a receipt is released.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures archive_release_next_rule(same, evidence, next)))]
pub fn archive_release_next(same: Option<bool>, evidence: bool) -> ArchiveReleaseNext {
    match same {
        Some(true) => {
            if evidence {
                ArchiveReleaseNext::ProveReplay
            } else {
                ArchiveReleaseNext::Replay
            }
        }
        Some(false) => ArchiveReleaseNext::Refuse,
        None => ArchiveReleaseNext::Release,
    }
}

// Rule — A Sandbox advances by exactly one revision, and never while its usage is being captured.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures archive_successor_rule(capturing, revision, next)))]
pub fn archive_successor(capturing: bool, revision: u64) -> Option<u64> {
    if capturing || revision == u64::MAX {
        None
    } else {
        Some(revision + 1)
    }
}

// Rule — Only a confirmed commit is acknowledged, and only an unanswered one may be read again at its own time.
#[cfg_attr(verus_keep_ghost, verus_spec(seen => ensures archive_commit_seen_rule(end, at, seen)))]
pub fn archive_commit_seen<E, T>(end: &CommitResolution<E>, at: Option<T>) -> CommitObservation<T> {
    match end {
        CommitResolution::Committed => CommitObservation::Acknowledged,
        CommitResolution::Unknown(_) => CommitObservation::Ambiguous(at),
        CommitResolution::Retry(_) | CommitResolution::Failed(_) => CommitObservation::Rejected,
    }
}
