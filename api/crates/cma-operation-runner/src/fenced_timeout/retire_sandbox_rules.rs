//! Plan the effects of a discovered, durable Sandbox retirement.

use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;

pub use cma_sandbox_domain::lease::origin_fence;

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
pub struct RetirementSealObservation<'a, E> {
    pub prefix: RetirementSealPrefix<'a>,
    pub origin: Option<u64>,
    pub slot_released: Option<Result<bool, E>>,
}

// Rule — Qualify the complete receipt lineage, nonzero original fence,
// admitted origin and explicit slot release before validating expected debts.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_seal_result(observed, action)))]
pub fn retirement_seal_action<E>(
    observed: RetirementSealObservation<'_, E>,
) -> RetirementSealAction {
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
        Some(Ok(true)) => RetirementSealAction::ReadExpectedDebts,
        _ => RetirementSealAction::Refused,
    }
}

/// The next effect of the retirement sweep before row execution.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementSweepAction<Store, Slot> {
    Finish,
    ReadPage(Store),
    ReadPolicy,
    SkipRow,
    ReserveSlot,
    ExecuteRow(Slot),
}

/// One observed sweep decision boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementSweepStage<Store, Slot> {
    Registration(Option<Store>),
    PageRows(usize),
    Row {
        placement: Option<bool>,
        reservation: Option<Option<Slot>>,
    },
}

// Rule — A registered sweep reads its page, only a nonempty page reads policy,
// and only accepted placement and an exact reserved slot permit dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_sweep_gate_result(stage, &action)))]
pub fn retirement_sweep_gate<Store, Slot>(
    stage: RetirementSweepStage<Store, Slot>,
) -> RetirementSweepAction<Store, Slot> {
    match stage {
        RetirementSweepStage::Registration(Some(store)) => RetirementSweepAction::ReadPage(store),
        RetirementSweepStage::Registration(None) | RetirementSweepStage::PageRows(0) => {
            RetirementSweepAction::Finish
        }
        RetirementSweepStage::PageRows(_) => RetirementSweepAction::ReadPolicy,
        RetirementSweepStage::Row {
            placement: Some(true),
            reservation: None,
        } => RetirementSweepAction::ReserveSlot,
        RetirementSweepStage::Row {
            placement: Some(true),
            reservation: Some(Some(slot)),
        } => RetirementSweepAction::ExecuteRow(slot),
        RetirementSweepStage::Row { .. } => RetirementSweepAction::SkipRow,
    }
}

/// Select the current cursor while retaining its exact key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementCursor<'a, Cursor> {
    pub cursor: &'a Cursor,
    pub placement_revision: u64,
}

// Rule — Reuse a cursor only on the same assignment revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_cursor_result(cursor, current_revision, result)))]
pub fn retirement_cursor<Cursor>(
    cursor: Option<RetirementCursor<'_, Cursor>>,
    current_revision: u64,
) -> Option<&Cursor> {
    match cursor {
        Some(cursor) if cursor.placement_revision == current_revision => Some(cursor.cursor),
        _ => None,
    }
}

/// A result at one of the terminal publication decision boundaries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementTerminalStage<'a, Parent> {
    Parent(Option<Parent>),
    Replay(Option<String>),
    Written(RetirementFence),
    Uncertain(&'a RetirementPublication),
    Readback(Option<Parent>),
}

/// The store effect or result selected after observing a terminal publication stage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementTerminalAction<'a, Parent> {
    CheckParent(Parent),
    Superseded,
    MissingDeadline,
    Replay(String),
    StaleFence,
    RecordEvent,
    ReadEnd(&'a str),
    CheckReadback(Parent),
    Unconfirmed,
}

// Rule — Only a found parent can advance and only an applied write can record
// the terminal event. Exact retired replies use their original purge date.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_terminal_result(stage, &action)))]
pub fn retirement_terminal_action<Parent>(
    stage: RetirementTerminalStage<'_, Parent>,
) -> RetirementTerminalAction<'_, Parent> {
    match stage {
        RetirementTerminalStage::Parent(Some(parent)) => {
            RetirementTerminalAction::CheckParent(parent)
        }
        RetirementTerminalStage::Parent(None)
        | RetirementTerminalStage::Written(RetirementFence::Superseded) => {
            RetirementTerminalAction::Superseded
        }
        RetirementTerminalStage::Replay(Some(deadline)) => {
            RetirementTerminalAction::Replay(deadline)
        }
        RetirementTerminalStage::Replay(None) => RetirementTerminalAction::MissingDeadline,
        RetirementTerminalStage::Written(RetirementFence::Stale) => {
            RetirementTerminalAction::StaleFence
        }
        RetirementTerminalStage::Written(RetirementFence::Current) => {
            RetirementTerminalAction::RecordEvent
        }
        RetirementTerminalStage::Uncertain(RetirementPublication::Retired { purge_after }) => {
            RetirementTerminalAction::ReadEnd(purge_after.as_str())
        }
        RetirementTerminalStage::Readback(Some(parent)) => {
            RetirementTerminalAction::CheckReadback(parent)
        }
        RetirementTerminalStage::Readback(None) | RetirementTerminalStage::Uncertain(_) => {
            RetirementTerminalAction::Unconfirmed
        }
    }
}

/// Values of the terminal update before BSON and the Home postimage are encoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RetirementWrite<'a> {
    pub sandbox: &'a str,
    pub write_fence: u64,
    pub from: SandboxStatus,
    pub to: SandboxStatus,
    pub revision: i64,
    pub at: &'a str,
    pub purge_after: &'a str,
}

// Rule — Advance the signed revision once and bind the Retiring-to-Retired
// update and event to the selected Sandbox, current fence and sampled times.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_write_result(sandbox, write_fence, previous_revision, at, purge_after, &plan)))]
pub fn retirement_write<'a>(
    sandbox: &'a str,
    write_fence: u64,
    previous_revision: i64,
    at: &'a str,
    purge_after: &'a str,
) -> Option<RetirementWrite<'a>> {
    let revision = previous_revision.checked_add(1)?;
    Some(RetirementWrite {
        sandbox,
        write_fence,
        from: SandboxStatus::Retiring,
        to: SandboxStatus::Retired,
        revision,
        at,
        purge_after,
    })
}

/// The two stored Home fields eligible for settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RetirementHomeFields<'a, Stored> {
    pub primary: Option<&'a Stored>,
    pub superseded: Option<&'a Stored>,
}

// Rule — Decode the primary Home only when present and non-null. Decode the
// superseded list whenever present, including a malformed null value.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures retirement_home_fields_result(primary, superseded, &fields)))]
pub fn retirement_home_fields<'a, Stored>(
    primary: Option<(&'a Stored, bool)>,
    superseded: Option<&'a Stored>,
) -> RetirementHomeFields<'a, Stored> {
    RetirementHomeFields {
        primary: match primary {
            Some((stored, false)) => Some(stored),
            _ => None,
        },
        superseded,
    }
}

/// How to fill a missing native Home cleanup plan from its retained evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementHomeCleanup<Attachment> {
    Keep,
    RecordAttachment(Attachment),
    RecordReservation,
}

/// The postimage of the two flags and any missing native Home cleanup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RetirementHomePlan<Attachment> {
    pub cleanup: RetirementHomeCleanup<Attachment>,
    pub native_cleaned: bool,
    pub home_released: bool,
}

// Rule — Mark the Home released and any native reservation cleaned. Preserve
// existing cleanup. Otherwise prefer the exact retained native attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_home_plan_result(native_cleanup_present, attachment, &plan)))]
pub fn retirement_home_plan<Attachment>(
    native_cleanup_present: Option<bool>,
    attachment: Option<(Attachment, bool)>,
) -> RetirementHomePlan<Attachment> {
    let cleanup = match (native_cleanup_present, attachment) {
        (Some(false), Some((attachment, true))) => {
            RetirementHomeCleanup::RecordAttachment(attachment)
        }
        (Some(false), _) => RetirementHomeCleanup::RecordReservation,
        _ => RetirementHomeCleanup::Keep,
    };
    RetirementHomePlan {
        cleanup,
        native_cleaned: native_cleanup_present.is_some(),
        home_released: true,
    }
}

/// Original native reservation and whether it already retains a cleanup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementNativeHome<'a, Request, Claim> {
    pub request: &'a Request,
    pub claim: Option<&'a Claim>,
    pub cleanup_present: bool,
}

/// Exact cleanup disposition for a retained native reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementCleanupWrite<'a, Request, Claim, Cleanup> {
    Keep,
    Attachment(Cleanup),
    Reservation {
        request: &'a Request,
        claim: Option<&'a Claim>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementNativeHomeWrite<'a, Request, Claim, Cleanup> {
    pub cleanup: RetirementCleanupWrite<'a, Request, Claim, Cleanup>,
    pub cleaned: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementHomeWrite<'a, Request, Claim, Cleanup> {
    pub native: Option<RetirementNativeHomeWrite<'a, Request, Claim, Cleanup>>,
    pub released: bool,
}

/// Materialize the missing cleanup of exactly the original reservation or attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(output =>
    requires retirement_home_cleanup_answers(&native, released, &receipt, build_attachment),
    ensures retirement_home_write_result(&native, released, &receipt, build_attachment, &output),
))]
pub fn retirement_home_write<'a, Request, Claim, Attachment, Cleanup, E>(
    native: Option<RetirementNativeHome<'a, Request, Claim>>,
    released: bool,
    receipt: Option<(Attachment, bool)>,
    build_attachment: impl FnOnce(Attachment) -> Result<Cleanup, E>,
) -> Result<RetirementHomeWrite<'a, Request, Claim, Cleanup>, E> {
    let presence = match &native {
        Some(original) => Some(original.cleanup_present),
        None => None,
    };
    let plan = retirement_home_plan(presence, if released { None } else { receipt });
    let native = match native {
        None => None,
        Some(original) => {
            let cleanup = match plan.cleanup {
                RetirementHomeCleanup::Keep => RetirementCleanupWrite::Keep,
                RetirementHomeCleanup::RecordAttachment(attachment) => {
                    RetirementCleanupWrite::Attachment(build_attachment(attachment)?)
                }
                RetirementHomeCleanup::RecordReservation => RetirementCleanupWrite::Reservation {
                    request: original.request,
                    claim: original.claim,
                },
            };
            Some(RetirementNativeHomeWrite {
                cleanup,
                cleaned: plan.native_cleaned,
            })
        }
    };
    Ok(RetirementHomeWrite {
        native,
        released: plan.home_released,
    })
}

/// Validate the unmodified Home, apply its write, and validate the actual postimage.
#[cfg_attr(verus_keep_ghost, verus_spec(output =>
    requires retirement_home_commit_answers(&home, validate, apply),
    ensures retirement_home_commit_result(&home, validate, apply, &output),
))]
pub fn retirement_home_commit<H, E>(
    home: H,
    validate: impl Fn(&H) -> Result<(), E>,
    apply: impl FnOnce(H) -> Result<H, E>,
) -> Result<H, E> {
    validate(&home)?;
    let home = apply(home)?;
    validate(&home)?;
    Ok(home)
}
