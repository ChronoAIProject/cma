//! When the stored row of a replaced prepared member may be deleted.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::OutboxStatus;

use crate::member_custody::same_optional_text;

#[cfg(verus_keep_ghost)]
include!("predecessor_retirement_spec.rs");

/// The provider objects that one detached member owns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DetachedMember<'a> {
    pub claim: &'a str,
    pub claim_uid: &'a str,
    pub sandbox: Option<&'a str>,
    pub sandbox_uid: &'a str,
    pub volume: &'a str,
    pub volume_uid: &'a str,
    pub pool: &'a str,
    pub image: &'a str,
}

/// What the row of a detached member says beside its provider objects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DetachedRow<'a> {
    /// The claim name that this deployment gives to the first runtime of the row.
    pub claim: &'a str,
    pub image: Option<&'a str>,
    pub generation: u64,
    pub same_receipt: bool,
    pub same_request: bool,
}

/// What a stored cleanup says about the end of its claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CleanupReceipt<'a> {
    pub evidence: Option<&'a str>,
    pub member: Option<&'a str>,
}

/// The claim that must be absent, with the receipt that its name alone gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EndedClaim<'a> {
    pub absent: &'a str,
    pub uid: Option<&'a str>,
    pub member: Option<&'a str>,
}

/// The state of the cleanup that the first Create of a member left behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorGuard {
    Open,
    Settled,
    Ended,
}

/// Why an old member stays as it is.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorRefusal {
    Owned,
    LeaseMissing,
    LeaseRemains,
    AdoptionUnproved,
    GuardEnded,
}

/// What happens to an old member now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorStep {
    EndClaim,
    Delete,
    CheckRetirement,
    Refuse(PredecessorRefusal),
}

/// The second cleanup of a member whose first one ended with an adoption.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementDebt<'a> {
    pub status: Option<&'a str>,
    pub same_member: bool,
    pub absent: bool,
}

/// What happens to an adopted old member now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementStep {
    Start,
    Wait,
    Delete,
    Refuse,
}

/// Whether the stored authority, the native claim and the row name one detached member.
/// Rule — Every name and identity must be equal, and the claim must be the first one of this row.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    ensures detached_member_rule(stored, origin, row, agrees),
))]
pub fn detached_member_agrees(
    stored: &DetachedMember<'_>,
    origin: &DetachedMember<'_>,
    row: &DetachedRow<'_>,
) -> bool {
    let same_sandbox = match (stored.sandbox, origin.sandbox) {
        (Some(stored), Some(origin)) => stored == origin,
        _ => false,
    };
    stored.claim == row.claim
        && row.same_receipt
        && row.same_request
        && row.generation == 1
        && origin.claim == stored.claim
        && origin.claim_uid == stored.claim_uid
        && same_sandbox
        && origin.sandbox_uid == stored.sandbox_uid
        && origin.volume == stored.volume
        && origin.volume_uid == stored.volume_uid
        && origin.pool == stored.pool
        && origin.image == stored.image
        && same_optional_text(row.image, Some(stored.image))
}

/// Whether every stored field of a cleanup still has the value that is expected of it.
/// Rule — One changed field is enough to refuse, wherever it stands.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    ensures cleanup_fields_rule(unchanged@, kept),
))]
pub fn cleanup_fields_kept(unchanged: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= unchanged@.len(),
            forall |field: int| 0 <= field < index ==> #[trigger] unchanged@[field],
        decreases unchanged@.len() - index,
    ))]
    while index < unchanged.len() {
        if !unchanged[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether a cleanup without a changed field lacks one that is expected of it.
/// Rule — The identities are added when the number of fields differs.
#[cfg_attr(verus_keep_ghost, verus_spec(missing =>
    ensures cleanup_identities_rule(stored, expected, missing),
))]
pub fn cleanup_identities_missing(stored: usize, expected: usize) -> bool {
    stored != expected
}

/// Whether an activated cleanup now waits for its worker.
/// Rule — Only a pending cleanup ends the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures cleanup_waits_rule(status, waits)))]
pub fn cleanup_waits(status: OutboxStatus) -> bool {
    match status {
        OutboxStatus::Pending => true,
        OutboxStatus::GuardPending | OutboxStatus::Settled | OutboxStatus::DeadLetter => false,
    }
}

/// Whether a stored cleanup proves that the claim of this member is absent.
/// Rule — The receipt must name this claim, alone or with its UID, and the cleanup must belong to the same member.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    ensures claim_absence_rule(receipt, claim, proved),
))]
pub fn claim_absence_proved(receipt: &CleanupReceipt<'_>, claim: &EndedClaim<'_>) -> bool {
    let Some(evidence) = receipt.evidence else {
        return false;
    };
    let named = match claim.uid {
        Some(uid) if !uid.is_empty() => {
            let mut current = claim.absent.to_owned();
            current.push_str(":uid:");
            current.push_str(uid);
            evidence == current.as_str()
        }
        _ => false,
    };
    (evidence == claim.absent || named) && same_optional_text(receipt.member, claim.member)
}

/// Whether an old member may be looked at although its ID can name a Sandbox.
/// Rule — A stored Sandbox with this ID owns the member, and then nothing else of it is read or changed.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures predecessor_owner_rule(sandbox_exists, refusal),
))]
pub fn predecessor_owner_refusal(sandbox_exists: bool) -> Option<PredecessorRefusal> {
    if sandbox_exists {
        Some(PredecessorRefusal::Owned)
    } else {
        None
    }
}

/// Read the state of the first cleanup.
/// Rule — Both pending states are open. A state without a name here has ended without a proof.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures predecessor_guard_rule(status, guard)))]
pub fn predecessor_guard(status: Option<&str>) -> PredecessorGuard {
    let Some(status) = status else {
        return PredecessorGuard::Ended;
    };
    if status == "guard_pending" || status == "pending" {
        PredecessorGuard::Open
    } else if status == "settled" {
        PredecessorGuard::Settled
    } else {
        PredecessorGuard::Ended
    }
}

/// Choose the next step for an old member.
/// Rule — A row goes only after its first cleanup has settled, its lease is gone and its claim is proved absent.
/// An open cleanup needs its lease. An adopted member needs a second cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures predecessor_step_rule(guard, lease, absent, adopted, step),
))]
pub fn predecessor_step(
    guard: PredecessorGuard,
    lease: bool,
    absent: bool,
    adopted: bool,
) -> PredecessorStep {
    match guard {
        PredecessorGuard::Open if lease => PredecessorStep::EndClaim,
        PredecessorGuard::Open => PredecessorStep::Refuse(PredecessorRefusal::LeaseMissing),
        PredecessorGuard::Settled if lease => {
            PredecessorStep::Refuse(PredecessorRefusal::LeaseRemains)
        }
        PredecessorGuard::Settled if absent => PredecessorStep::Delete,
        PredecessorGuard::Settled if adopted => PredecessorStep::CheckRetirement,
        PredecessorGuard::Settled => PredecessorStep::Refuse(PredecessorRefusal::AdoptionUnproved),
        PredecessorGuard::Ended => PredecessorStep::Refuse(PredecessorRefusal::GuardEnded),
    }
}

/// Choose the next step for an adopted old member from its second cleanup.
/// Rule — The row goes only after this cleanup has settled and proves the claim absent.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_step_rule(debt, step)))]
pub fn retirement_step(debt: Option<RetirementDebt<'_>>) -> RetirementStep {
    let Some(debt) = debt else {
        return RetirementStep::Start;
    };
    let Some(status) = debt.status else {
        return RetirementStep::Refuse;
    };
    if status == "pending" && debt.same_member {
        RetirementStep::Wait
    } else if status == "settled" && debt.absent {
        RetirementStep::Delete
    } else {
        RetirementStep::Refuse
    }
}

/// The stored reason of a refusal.
/// Rule — Every refusal keeps its own text.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures predecessor_refusal_rule(refusal, reason)))]
pub fn predecessor_refusal(refusal: PredecessorRefusal) -> &'static str {
    match refusal {
        PredecessorRefusal::Owned => "predecessor_prepared_is_owned",
        PredecessorRefusal::LeaseMissing => "predecessor_prepared_lease_unproven",
        PredecessorRefusal::LeaseRemains => "predecessor_prepared_lease_remains",
        PredecessorRefusal::AdoptionUnproved => "predecessor_prepared_adoption_unproven",
        PredecessorRefusal::GuardEnded => "predecessor_prepared_guard_terminal",
    }
}
