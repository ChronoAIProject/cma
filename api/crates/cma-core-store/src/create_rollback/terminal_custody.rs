//! Custody checks shared by Create rollback publication and readback.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
    OpExecPhase,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("terminal_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettledCreateRead {
    Superseded,
    StaleFence,
    ContinueProvisioning,
    WrongPhase,
    CheckCleanup,
}

/// Route the first majority read before inspecting cleanup or seeking a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures settled_create_read_rule(status, stored, expected, receipt_fence, result)
))]
pub fn settled_create_read(
    status: SandboxStatus,
    stored: Option<&ActiveOpLease>,
    expected: &ActiveOpLease,
    receipt_fence: Option<i64>,
) -> SettledCreateRead {
    let Some(stored) = stored else {
        return SettledCreateRead::Superseded;
    };
    let stored = stored.observe();
    let expected = expected.observe();
    if stored.fence != expected.fence {
        return SettledCreateRead::StaleFence;
    }
    if matches!(status, SandboxStatus::Provisioning) {
        return SettledCreateRead::ContinueProvisioning;
    }
    if matches!(status, SandboxStatus::Failed)
        && stored.id == expected.id
        && stored.kind as u8 == expected.kind as u8
        && matches!(receipt_fence, Some(fence) if fence as i128 == stored.fence as i128)
        && !matches!(stored.phase, OpExecPhase::FencingRollback)
    {
        return SettledCreateRead::WrongPhase;
    }
    SettledCreateRead::CheckCleanup
}

/// Confirm that the retained failed row carries the original rollback custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_terminal_custody_rule(status, stored, expected, receipt_fence, result)
))]
pub fn create_terminal_custody(
    status: SandboxStatus,
    stored: &ActiveOpLease,
    expected: &ActiveOpLease,
    receipt_fence: Option<i64>,
) -> bool {
    let stored = stored.observe();
    let expected = expected.observe();
    matches!(status, SandboxStatus::Failed)
        && stored.id == expected.id
        && stored.kind as u8 == expected.kind as u8
        && stored.fence == expected.fence
        && stored.owner == expected.owner
        && matches!(stored.phase, OpExecPhase::FencingRollback)
        && matches!(receipt_fence, Some(fence) if fence as i128 == stored.fence as i128)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateStatusError {
    InvalidStatus,
    InvalidRecord,
    Disagrees,
}

/// Return the stored tag only when both status projections agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_status_projection_rule(top_level, record, result)
))]
pub fn create_status_projection<'a>(
    top_level: Option<&'a str>,
    record: Option<&str>,
) -> Result<&'a str, CreateStatusError> {
    let Some(top_level) = top_level else {
        return Err(CreateStatusError::InvalidStatus);
    };
    let Some(record) = record else {
        return Err(CreateStatusError::InvalidRecord);
    };
    if top_level == record {
        Ok(top_level)
    } else {
        Err(CreateStatusError::Disagrees)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREPARED_CLAIM_CLEANUP: &str = "op_prepared_claim_cleanup";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateCleanupRead<'a, T> {
    Absent,
    Required,
    Prepared {
        cleanup: &'a T,
        field: &'static str,
    },
    Journal {
        cleanup: &'a T,
        posts: &'static str,
        claim: &'static str,
        field: &'static str,
        path: &'static str,
    },
}

/// Choose the stored cleanup field from the original operation and row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_cleanup_read_rule(kind, has_detached_authority, cleanup, result)
))]
pub fn create_cleanup_read<T>(
    kind: MajorOpKind,
    has_detached_authority: bool,
    cleanup: Option<&T>,
) -> CreateCleanupRead<'_, T> {
    let prepared = matches!(kind, MajorOpKind::ClaimPreparedSandbox)
        || matches!(kind, MajorOpKind::ProvisionSandbox) && has_detached_authority;
    match (cleanup, prepared) {
        (None, false) => CreateCleanupRead::Absent,
        (None, true) => CreateCleanupRead::Required,
        (Some(cleanup), true) => CreateCleanupRead::Prepared {
            cleanup,
            field: PREPARED_CLAIM_CLEANUP,
        },
        (Some(cleanup), false) => CreateCleanupRead::Journal {
            cleanup,
            posts: "op_create_provider_posts",
            claim: "claim",
            field: "claim_cleanup",
            path: "op_create_provider_posts.claim.claim_cleanup",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TerminalPredicatePlan {
    pub expression: &'static str,
    pub conjunction: &'static str,
    pub equality: &'static str,
    pub terms: [(&'static str, &'static str); 3],
}

/// Require both stored status projections and the rollback phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_terminal_predicate_rule(&result)
))]
pub fn create_terminal_predicate() -> TerminalPredicatePlan {
    let failed = SandboxStatus::Failed.as_str();
    TerminalPredicatePlan {
        expression: "$expr",
        conjunction: "$and",
        equality: "$eq",
        terms: [
            ("$status", failed),
            ("$record.status", failed),
            ("$op_lease.phase", "fencing_rollback"),
        ],
    }
}
