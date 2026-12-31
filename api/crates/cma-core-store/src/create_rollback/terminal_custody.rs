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

/// Rule — A parent that is gone is superseded before any of its fields is read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_parent_rule(row, result)))]
pub fn settled_parent<R>(row: Option<R>) -> Result<R, SettledCreateRead> {
    match row {
        Some(row) => Ok(row),
        None => Err(SettledCreateRead::Superseded),
    }
}

/// Rule — A recorded cleanup counts only when it equals the requested one. A missing record is refused without a comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recorded matches Some(found) ==> same.requires((found,)),
    ensures recorded_cleanup_rule(recorded, same, result)
))]
pub fn recorded_cleanup<R: Copy, E>(
    recorded: Option<R>,
    same: impl FnOnce(R) -> Result<bool, E>,
) -> Result<Option<R>, E> {
    match recorded {
        Some(found) => match same(found) {
            Ok(true) => Ok(Some(found)),
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        },
        None => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettledConfirmation<E> {
    Confirmed,
    WrongCustody,
    Failed(E),
}

/// Rule — A settled rollback is confirmed by its lease and custody first, and by its cleanup last.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        lease matches Some(lease) ==> custody.requires((lease,)),
        cleanup.requires(()),
    ensures settled_confirmation_rule(lease, custody, cleanup, result)
))]
pub fn settled_confirmation<L, E>(
    lease: Option<L>,
    custody: impl FnOnce(L) -> Result<bool, E>,
    cleanup: impl FnOnce() -> Result<(), E>,
) -> SettledConfirmation<E> {
    let Some(lease) = lease else {
        return SettledConfirmation::WrongCustody;
    };
    match custody(lease) {
        Err(error) => SettledConfirmation::Failed(error),
        Ok(false) => SettledConfirmation::WrongCustody,
        Ok(true) => match cleanup() {
            Err(error) => SettledConfirmation::Failed(error),
            Ok(()) => SettledConfirmation::Confirmed,
        },
    }
}

/// Rule — A rollback counts as replayed only when the row still matches and its confirmation passes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires matched matches Some(row) ==> confirm.requires((row,)),
    ensures settled_replay_rule(matched, confirm, result)
))]
pub fn settled_replay<R, E>(
    matched: Option<R>,
    confirm: impl FnOnce(R) -> Result<(), E>,
) -> Result<bool, E> {
    match matched {
        Some(row) => match confirm(row) {
            Ok(()) => Ok(true),
            Err(error) => Err(error),
        },
        None => Ok(false),
    }
}
