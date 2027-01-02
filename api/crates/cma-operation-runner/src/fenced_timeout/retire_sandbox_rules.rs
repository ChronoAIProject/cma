//! Plan the effects of a discovered, durable Sandbox retirement.

use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retire_sandbox_rules_spec.rs");

/// The persisted identity to send to the retirement store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetireSandboxTarget<'a, Sandbox, Owner> {
    pub sandbox: &'a Sandbox,
    pub owner: &'a Owner,
    pub operation_id: &'a str,
    pub write_fence: u64,
}

/// Facts obtained before the first store call or after legacy seal recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementObservation<'a, Sandbox, Owner, Error> {
    Discovered {
        sandbox: &'a Sandbox,
        owner: &'a Owner,
        lease: &'a ActiveOpLease,
        needs_operator_seal: bool,
    },
    SealReturned {
        target: RetireSandboxTarget<'a, Sandbox, Owner>,
        result: Result<(), Error>,
    },
}

/// Exactly one next action for the sweep's store adapter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementAction<'a, Sandbox, Owner, Error> {
    Seal(RetireSandboxTarget<'a, Sandbox, Owner>),
    Publish(RetireSandboxTarget<'a, Sandbox, Owner>),
    Refused(Error),
}

// Rule — Publish using the discovered lease even when its execution budget has elapsed. A legacy operator seal must first succeed on that same target.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_sweep_result(observed, &action)))]
pub fn retirement_action<'a, Sandbox, Owner, Error>(
    observed: RetirementObservation<'a, Sandbox, Owner, Error>,
) -> RetirementAction<'a, Sandbox, Owner, Error> {
    match observed {
        RetirementObservation::Discovered {
            sandbox,
            owner,
            lease,
            needs_operator_seal,
        } => {
            let custody = lease.observe();
            let target = RetireSandboxTarget {
                sandbox,
                owner,
                operation_id: custody.id,
                write_fence: custody.fence,
            };
            if needs_operator_seal {
                RetirementAction::Seal(target)
            } else {
                RetirementAction::Publish(target)
            }
        }
        RetirementObservation::SealReturned { target, result } => match result {
            Ok(()) => RetirementAction::Publish(target),
            Err(error) => RetirementAction::Refused(error),
        },
    }
}

/// The durable result of the existing retirement publication transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementPublication {
    Pending,
    Retired { purge_after: String },
    StaleFence,
    Superseded,
}

// Rule — Fold one publication into the page. A retired row adds one and the first refusal is the page result.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures retirement_progress_result(page, publication, progress)))]
pub fn retirement_progress<E>(
    page: Result<usize, E>,
    publication: Result<RetirementPublication, E>,
) -> Result<usize, E> {
    match (page, publication) {
        (Err(first), _) | (Ok(_), Err(first)) => Err(first),
        (Ok(completed), Ok(RetirementPublication::Retired { .. })) => {
            Ok(completed.saturating_add(1))
        }
        (Ok(completed), Ok(_)) => Ok(completed),
    }
}

/// The current-fence observation made by the store on the selected Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementFence {
    Current,
    Stale,
    Superseded,
}

/// Whether the observed parent may read or replay its retirement seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementPublicationSource<'a> {
    StaleFence,
    Superseded,
    Retiring(&'a ActiveOpLease),
    Retired(&'a ActiveOpLease),
}

// Rule — A stale fence wins before the lease and status checks. A current retirement can read the seal with the exact observed lease.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_publication_source_result(fence, lease, status, operation, &source)))]
pub fn retirement_publication_source<'a>(
    fence: RetirementFence,
    lease: Option<&'a ActiveOpLease>,
    status: SandboxStatus,
    operation: &str,
) -> RetirementPublicationSource<'a> {
    match fence {
        RetirementFence::Stale => return RetirementPublicationSource::StaleFence,
        RetirementFence::Superseded => return RetirementPublicationSource::Superseded,
        RetirementFence::Current => {}
    }
    let Some(lease) = lease else {
        return RetirementPublicationSource::Superseded;
    };
    let current = lease.observe();
    if !matches!(current.kind, MajorOpKind::RetireSandbox) || current.id != operation {
        return RetirementPublicationSource::Superseded;
    }
    match status {
        SandboxStatus::Retiring => RetirementPublicationSource::Retiring(lease),
        SandboxStatus::Retired => RetirementPublicationSource::Retired(lease),
        _ => RetirementPublicationSource::Superseded,
    }
}

/// Results actually obtained from the three finality reads in this transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct RetirementFinality {
    pub debts_closed: Option<bool>,
    pub pool_cleanup_pending: Option<bool>,
    pub archive_pending: Option<bool>,
}

/// The next publication action on the same transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementFinalityAction {
    Pending,
    ReadDebts,
    ReadPoolCleanup,
    ReadArchive,
    WriteRetired,
}

// Rule — Read exact debt, pool Claim and archive evidence in order. A clear archive cannot authorize the write without both preceding observations.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_finality_result(observed, step)))]
pub fn retirement_finality_action(observed: RetirementFinality) -> RetirementFinalityAction {
    match observed.debts_closed {
        None => return RetirementFinalityAction::ReadDebts,
        Some(false) => return RetirementFinalityAction::Pending,
        Some(true) => {}
    }
    match observed.pool_cleanup_pending {
        None => return RetirementFinalityAction::ReadPoolCleanup,
        Some(true) => return RetirementFinalityAction::Pending,
        Some(false) => {}
    }
    match observed.archive_pending {
        None => RetirementFinalityAction::ReadArchive,
        Some(true) => RetirementFinalityAction::Pending,
        Some(false) => RetirementFinalityAction::WriteRetired,
    }
}

/// The exact Sandbox, owner, operation and write fence of a retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
    pub write_fence: u64,
}

// Rule — Confirm terminal publication only from the exact retired postimage and its original purge deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_readback_result(expected, purge_after, observed, status, stored_purge_after, matches)))]
pub fn retirement_readback_matches(
    expected: RetirementIdentity<'_>,
    purge_after: &str,
    observed: RetirementIdentity<'_>,
    status: SandboxStatus,
    stored_purge_after: Option<&str>,
) -> bool {
    let exact_deadline = match stored_purge_after {
        Some(stored) => stored == purge_after,
        None => false,
    };
    observed.sandbox == expected.sandbox
        && observed.owner == expected.owner
        && matches!(status, SandboxStatus::Retired)
        && exact_deadline
        && observed.operation == expected.operation
        && observed.write_fence == expected.write_fence
}

/// Evidence known before reading the admitted fence of the retained receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementSealPrefix<'a> {
    pub receipt: RetirementIdentity<'a>,
    pub parent: RetirementIdentity<'a>,
    pub kind: MajorOpKind,
}

/// Whether the stored receipt may be checked against its original fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementSealAction {
    Refused,
    ReadOrigin,
    ReadSlotRelease,
    ReadExpectedDebts,
}

/// A retirement proof stage. The origin and slot observations are obtained
/// only after all earlier identity and fence qualifications have passed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementSealObservation<'a> {
    pub prefix: RetirementSealPrefix<'a>,
    pub origin: Option<u64>,
    pub slot_released: Option<Option<bool>>,
}

// Rule — Qualify the complete receipt lineage, nonzero original fence,
// admitted origin and explicit slot release before validating expected debts.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_seal_result(observed, action)))]
pub fn retirement_seal_action(observed: RetirementSealObservation<'_>) -> RetirementSealAction {
    let receipt = observed.prefix.receipt;
    let parent = observed.prefix.parent;
    if receipt.sandbox != parent.sandbox
        || receipt.owner != parent.owner
        || !matches!(observed.prefix.kind, MajorOpKind::RetireSandbox)
        || receipt.operation != parent.operation
        || receipt.write_fence == 0
        || receipt.write_fence > parent.write_fence
    {
        return RetirementSealAction::Refused;
    }
    let Some(origin) = observed.origin else {
        return RetirementSealAction::ReadOrigin;
    };
    if receipt.write_fence != origin {
        return RetirementSealAction::Refused;
    }
    match observed.slot_released {
        None => RetirementSealAction::ReadSlotRelease,
        Some(Some(true)) => RetirementSealAction::ReadExpectedDebts,
        _ => RetirementSealAction::Refused,
    }
}
