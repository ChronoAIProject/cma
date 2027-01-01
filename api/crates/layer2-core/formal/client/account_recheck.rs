use layer2_core::account_deletion::{
    blocked_recheck, claim_effect_is_live, BlockedRecheck, ErasureBlock, ErasureFailureCode,
    RetirementObservation,
};
use vstd::prelude::*;

verus! {

pub fn recheck_requires_a_due_hold_or_an_observed_retirement() {
    let bill = ErasureBlock::BillingSettlementPending;
    let archive = ErasureBlock::RetirementArchiveHold { sandbox_id: "sbx_archive".to_string() };
    let home = ErasureBlock::HomeNotFinal { sandbox_id: "sbx_home".to_string() };
    let unavailable = ErasureBlock::ObjectStoreRefused { reason: ErasureFailureCode::Unavailable };
    let limited = ErasureBlock::ObjectStoreRefused { reason: ErasureFailureCode::RateLimited };
    let denied = ErasureBlock::ObjectStoreRefused { reason: ErasureFailureCode::PermissionDenied };
    let unsupported = ErasureBlock::ObjectStoreRefused { reason: ErasureFailureCode::Unsupported };
    let invalid = ErasureBlock::ObjectStoreRefused { reason: ErasureFailureCode::InvalidResponse };
    let corrupt = ErasureBlock::CorruptRecord { collection: "fixture".to_string() };
    let residue = ErasureBlock::ResidueFound { classes: Vec::new() };
    let failed = ErasureBlock::SandboxRetirementFailed { sandbox_id: "sbx_failed".to_string() };

    let early = blocked_recheck(Some(&bill), Some("owner"), true, true, Some(1000), Some(1000), 1899, RetirementObservation::Unread);
    let due = blocked_recheck(Some(&bill), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let scheduled = blocked_recheck(Some(&bill), Some("owner"), true, true, Some(1000), Some(1901), 1900, RetirementObservation::Unread);
    let running = blocked_recheck(Some(&bill), Some("owner"), false, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let leased = blocked_recheck(Some(&bill), Some("owner"), true, false, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let unlogged = blocked_recheck(Some(&bill), Some("owner"), true, true, None, Some(1000), 1900, RetirementObservation::Unread);
    let archive = blocked_recheck(Some(&archive), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let home = blocked_recheck(Some(&home), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let unavailable = blocked_recheck(Some(&unavailable), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let limited = blocked_recheck(Some(&limited), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let denied = blocked_recheck(Some(&denied), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let unsupported = blocked_recheck(Some(&unsupported), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let invalid = blocked_recheck(Some(&invalid), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let corrupt = blocked_recheck(Some(&corrupt), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let residue = blocked_recheck(Some(&residue), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let observe = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Unread);
    let still = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900, RetirementObservation::Missing);
    let recovered = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900,
        RetirementObservation::Read { sandbox_id: "sbx_failed", owner: "owner", retired: true });
    let foreign_owner = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900,
        RetirementObservation::Read { sandbox_id: "sbx_failed", owner: "other", retired: true });
    let foreign_sandbox = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900,
        RetirementObservation::Read { sandbox_id: "sbx_other", owner: "owner", retired: true });
    let active = blocked_recheck(Some(&failed), Some("owner"), true, true, Some(1000), Some(1000), 1900,
        RetirementObservation::Read { sandbox_id: "sbx_failed", owner: "owner", retired: false });

    let ghost timing = early is KeepBlocked && due is Rearm && scheduled is KeepBlocked && running is KeepBlocked && leased is KeepBlocked && unlogged is KeepBlocked;
    let ghost automatic = archive is Rearm && home is Rearm && unavailable is Rearm && limited is Rearm;
    let ghost intervention = denied is KeepBlocked && unsupported is KeepBlocked && invalid is KeepBlocked && corrupt is KeepBlocked && residue is KeepBlocked;
    let ghost after_recovery = (observe matches BlockedRecheck::ObserveRetirement { sandbox_id, owner }
        && sandbox_id@ == "sbx_failed"@ && owner@ == "owner"@)
        && still is Defer && recovered is Rearm && foreign_owner is Defer && foreign_sandbox is Defer && active is Defer;
    assert(timing && automatic && intervention && after_recovery); // checks blocked_recheck_rule with recheck_requires_a_due_hold_or_an_observed_retirement in blocked_recheck_respects_persisted_state_and_reason
}

pub fn an_effect_requires_a_strictly_live_claim() {
    let live = claim_effect_is_live(Some(30), Some(29));
    let at_expiry = claim_effect_is_live(Some(30), Some(30));
    let expired = claim_effect_is_live(Some(30), Some(31));
    let missing_expiry = claim_effect_is_live(None, Some(29));
    let missing_now = claim_effect_is_live(Some(30), None);
    assert(live && !at_expiry && !expired && !missing_expiry && !missing_now); // checks claim_effect_live_rule with an_effect_requires_a_strictly_live_claim in effect_admission_refuses_an_expired_or_unreadable_lease
}

}
