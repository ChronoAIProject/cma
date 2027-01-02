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

// Rule — Count only a retired parent and retain the first failure in discovery order.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures retirement_progress_result(first_error, publication, progress)))]
pub fn retirement_progress<E>(
    first_error: Option<E>,
    publication: Result<Option<String>, E>,
) -> (usize, Option<E>) {
    match (publication, first_error) {
        (Ok(Some(_)), first) => (1, first),
        (Err(error), None) => (0, Some(error)),
        (_, first) => (0, first),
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

/// The result of the last finality read inside the publication transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementFinality {
    DebtsClosed(bool),
    PoolCleanupPending(bool),
    ArchivePending(bool),
}

/// The next publication action on the same transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementFinalityAction {
    Pending,
    ReadPoolCleanup,
    ReadArchive,
    WriteRetired,
}

// Rule — A publication must see exact original debts settled, then no matching pool cleanup pending, then no archive pending.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_finality_result(observed, step)))]
pub fn retirement_finality_action(observed: RetirementFinality) -> RetirementFinalityAction {
    match observed {
        RetirementFinality::DebtsClosed(true) => RetirementFinalityAction::ReadPoolCleanup,
        RetirementFinality::PoolCleanupPending(false) => RetirementFinalityAction::ReadArchive,
        RetirementFinality::ArchivePending(false) => RetirementFinalityAction::WriteRetired,
        _ => RetirementFinalityAction::Pending,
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
