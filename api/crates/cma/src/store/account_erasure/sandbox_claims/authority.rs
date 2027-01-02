//! Select and verify the authority to claim a Sandbox for account erasure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRequest<'a> {
    Skip,
    Wait,
    Missing,
    Read(&'a str),
}

/// The outer option records whether an operations map is present.
#[cfg_attr(verus_keep_ghost, verus_spec(request =>
    ensures erasure_claim_request_rule(operation, retained@, request),
))]
pub fn claim_request<'a>(
    operation: Option<Option<&'a str>>,
    retained: &[bool],
) -> ClaimRequest<'a> {
    match operation {
        Some(None) => ClaimRequest::Missing,
        Some(Some(deletion)) => ClaimRequest::Read(deletion),
        None => {
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant index <= retained.len(), operation is None,
                    forall |i: int| 0 <= i < index ==> !#[trigger] retained@[i],
                decreases retained.len() - index
            ))]
            while index < retained.len() {
                if retained[index] {
                    #[cfg(verus_keep_ghost)]
                    proof! {
                        assert(exists |i: int| 0 <= i < retained@.len() && #[trigger] retained@[i]) by {
                            assert(retained@[index as int]);
                        }
                    }
                    return ClaimRequest::Wait;
                }
                index += 1;
            }
            ClaimRequest::Skip
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimReceipt<'a> {
    pub deletion: &'a str,
    pub subject: Option<&'a str>,
    pub running: bool,
    pub erasing_records: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures erasure_claim_receipt_rule(expected, subject, retained, allowed),
))]
pub fn claim_receipt_matches(
    expected: &str,
    subject: &str,
    retained: Option<ClaimReceipt<'_>>,
) -> bool {
    matches!(retained, Some(receipt)
        if receipt.deletion == expected
            && receipt.subject == Some(subject)
            && receipt.running
            && receipt.erasing_records)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimWriteAction {
    Wait,
    ReadBack,
    Confirmed,
}

/// Read back only a single match and publish only a confirmed readback.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_claim_write_rule(matched, present, action),
))]
pub fn claim_write_action(matched: u64, present: Option<bool>) -> ClaimWriteAction {
    if matched != 1 {
        return ClaimWriteAction::Wait;
    }
    match present {
        None => ClaimWriteAction::ReadBack,
        Some(false) => ClaimWriteAction::Wait,
        Some(true) => ClaimWriteAction::Confirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuotaEvidence {
    pub retirement_lease: bool,
    pub slot_released: bool,
    pub receipt_present: bool,
    pub origin_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxDeleteStage {
    ReadQuotaReceipt,
    CheckOwner,
    Hold,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_sandbox_quota_rule(evidence, verified, next),
))]
pub fn sandbox_quota_stage(evidence: &QuotaEvidence, verified: Option<bool>) -> SandboxDeleteStage {
    let required = evidence.retirement_lease
        || evidence.slot_released
        || evidence.receipt_present
        || evidence.origin_present;
    if !required {
        return SandboxDeleteStage::CheckOwner;
    }
    match verified {
        None => SandboxDeleteStage::ReadQuotaReceipt,
        Some(true) => SandboxDeleteStage::CheckOwner,
        Some(false) => SandboxDeleteStage::Hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerDebtStage {
    Read,
    Qualify,
    Hold,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_sandbox_owner_debts_rule(first, closed, next),
))]
pub fn sandbox_owner_debt_stage(first: bool, closed: Option<bool>) -> OwnerDebtStage {
    if !first {
        return OwnerDebtStage::Qualify;
    }
    match closed {
        None => OwnerDebtStage::Read,
        Some(true) => OwnerDebtStage::Qualify,
        Some(false) => OwnerDebtStage::Hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxPage {
    Removed(u64),
    Deferred,
    Blocked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxPageEnd<E> {
    Commit(u64),
    Abort(Result<u64, E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures erasure_sandbox_page_end_rule(page, end),
))]
pub fn sandbox_page_end<E>(page: Result<SandboxPage, E>) -> SandboxPageEnd<E> {
    match page {
        Ok(SandboxPage::Removed(count)) => SandboxPageEnd::Commit(count),
        Ok(SandboxPage::Deferred) => SandboxPageEnd::Commit(0),
        Ok(SandboxPage::Blocked) => SandboxPageEnd::Abort(Ok(0)),
        Err(error) => SandboxPageEnd::Abort(Err(error)),
    }
}
