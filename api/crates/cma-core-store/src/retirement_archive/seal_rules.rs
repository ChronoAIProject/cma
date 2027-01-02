//! Route an archive through the evidence of its original Sandbox retirement.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("seal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveLeaseField<T> {
    Missing,
    Null,
    Stored(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OriginalArchiveLease<T> {
    Historical,
    Numbered(T),
    Refused,
}

/// Rule — Match the original Sandbox and owner before choosing the historical or numbered seal.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    requires archive_original_owner_answer(&id, expected_id, owner, equal),
    ensures archive_original_route_result(&id, expected_id, owner, &lease, equal, &route),
))]
pub fn archive_original_route<'a, T, B, E>(
    id: Result<&str, E>,
    expected_id: &str,
    owner: (Option<&'a B>, Option<&'a B>),
    lease: ArchiveLeaseField<T>,
    equal: impl FnOnce(Option<&'a B>, Option<&'a B>) -> bool,
) -> OriginalArchiveLease<T> {
    match id {
        Ok(id) if id == expected_id && equal(owner.0, owner.1) => match lease {
            ArchiveLeaseField::Stored(lease) => OriginalArchiveLease::Numbered(lease),
            ArchiveLeaseField::Missing | ArchiveLeaseField::Null => {
                OriginalArchiveLease::Historical
            }
        },
        _ => OriginalArchiveLease::Refused,
    }
}

/// Rule — Match the exact decoded original evidence text, refusing a failed read.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures archive_evidence_text_result(&actual, expected, matches),
))]
pub fn archive_evidence_text_matches<E>(actual: Result<&str, E>, expected: &str) -> bool {
    matches!(actual, Ok(actual) if actual == expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoricalArchiveSeal<'a> {
    Parent {
        status: SandboxStatus,
        revision: u64,
        expected: u64,
    },
    Intent {
        digest: &'a str,
        expected_digest: &'a str,
        sandbox: &'a str,
        expected_sandbox: &'a str,
        transition: Option<SandboxStatus>,
    },
}

/// Rule — Check a historical archive's original parent before validating its exact retirement event.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures historical_archive_seal_result(&observed, valid),
))]
pub fn historical_archive_seal(observed: HistoricalArchiveSeal<'_>) -> bool {
    match observed {
        HistoricalArchiveSeal::Parent {
            status,
            revision,
            expected,
        } => matches!(status, SandboxStatus::Retiring) && revision == expected,
        HistoricalArchiveSeal::Intent {
            digest,
            expected_digest,
            sandbox,
            expected_sandbox,
            transition,
        } => {
            digest == expected_digest
                && sandbox == expected_sandbox
                && matches!(transition, Some(SandboxStatus::Retiring))
        }
    }
}

/// Rule — The original archive requires an executing Retire lease with a nonzero fence and an explicit slot release.
#[cfg_attr(verus_keep_ghost, verus_spec(fence =>
    ensures archive_original_fence_result(kind, phase, current, &slot, fence),
))]
pub fn archive_original_fence<E>(
    kind: MajorOpKind,
    phase: OpExecPhase,
    current: u64,
    slot: Result<bool, E>,
) -> Option<u64> {
    if matches!(kind, MajorOpKind::RetireSandbox)
        && matches!(phase, OpExecPhase::Executing)
        && current > 0
        && matches!(slot, Ok(true))
    {
        Some(current)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NumberedArchiveSeal<'a, E> {
    Lease {
        original: Result<u64, E>,
        admitted_id: &'a str,
        current_id: &'a str,
    },
    Fences {
        admitted: u64,
        current: u64,
    },
}

/// Rule — Require the exact original operation before qualifying both retained origin fences.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures archive_numbered_seal_result(&observed, valid),
))]
pub fn archive_numbered_seal<E>(observed: NumberedArchiveSeal<'_, E>) -> bool {
    match observed {
        NumberedArchiveSeal::Lease {
            original,
            admitted_id,
            current_id,
        } => original.is_ok() && admitted_id == current_id,
        NumberedArchiveSeal::Fences { admitted, current } => admitted == current,
    }
}
