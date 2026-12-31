use cma_sandbox_ops::outbox_debt_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_outbox_claim_revision_rule(raw: Option<i64>) {
    let revision = outbox_claim_revision(raw);
    assert(revision.is_some() ==> raw.is_some());
    let valid = outbox_claim_revision(Some(7));
    assert(valid == Some(7u64));
    let zero = outbox_claim_revision(Some(0));
    assert(zero.is_none()); // checks outbox_claim_revision_rule with outbox_debt_client::check_outbox_claim_revision_rule in outbox_debt::outbox_claim_revision_rule
}
pub fn check_outbox_claim_metadata_rule() {
    let no_claim = outbox_claim_metadata(ClaimShape::Missing, false, false, false, false, false);
    assert(no_claim);
    let valid = outbox_claim_metadata(ClaimShape::Document, true, true, true, true, true);
    assert(valid);
    let malformed = outbox_claim_metadata(ClaimShape::Document, true, true, true, true, false);
    assert(!malformed); // checks outbox_claim_metadata_rule with outbox_debt_client::check_outbox_claim_metadata_rule in outbox_debt::outbox_claim_metadata_rule
}
pub fn check_outbox_counter_exhaustion_rule() {
    let invalid = outbox_counter_exhaustion(0, Some(i64::MAX as u64));
    assert(invalid);
    let last_safe = outbox_counter_exhaustion(i64::MAX as u64 - 1, None);
    assert(!last_safe); // checks outbox_counter_exhaustion_rule with outbox_debt_client::check_outbox_counter_exhaustion_rule in outbox_debt::outbox_counter_exhaustion_rule
}
pub fn check_outbox_mint_anchor_rule(activated: Option<i64>, dispatched: Option<i64>) {
    let anchor = outbox_mint_anchor(activated, dispatched);
    assert(anchor.is_none() ==> activated.is_none() && dispatched.is_none());
    let missing = outbox_mint_anchor(None, None);
    assert(missing.is_none());
    let later = outbox_mint_anchor(Some(10), Some(20));
    assert(later == Some(20i64)); // checks outbox_mint_anchor_rule with outbox_debt_client::check_outbox_mint_anchor_rule in outbox_debt::outbox_mint_anchor_rule
}
pub fn check_credential_custody_action_rule(lineage: bool, sealed: bool, parent: bool) {
    let action = credential_custody_action(lineage, sealed, parent);
    assert(action is Fence ==> parent);
    let preserved = credential_custody_action(true, false, true);
    assert(preserved is Fence);
    let missing = credential_custody_action(true, false, false);
    assert(missing is Superseded); // checks credential_custody_action_rule with outbox_debt_client::check_credential_custody_action_rule in outbox_debt::credential_custody_action_rule
}
pub fn check_refill_guard_rule() {
    let valid = refill_guard(true, true, true, true);
    assert(valid);
    let foreign = refill_guard(true, true, false, true);
    assert(!foreign); // checks refill_guard_rule with outbox_debt_client::check_refill_guard_rule in outbox_debt::refill_guard_rule
}
pub fn check_historical_credential_evidence_rule() {
    let historical = historical_credential_evidence(false, 0, true);
    assert(historical);
    let absent = historical_credential_evidence(false, 0, false);
    assert(!absent); // checks historical_credential_evidence_rule with outbox_debt_client::check_historical_credential_evidence_rule in outbox_debt::historical_credential_evidence_rule
}
pub fn check_linked_guard_scope_rule() {
    let replaced = linked_guard_scope(true, true, true, 7, 8);
    assert(replaced);
    let same_fence = linked_guard_scope(true, true, true, 7, 7);
    assert(!same_fence); // checks linked_guard_scope_rule with outbox_debt_client::check_linked_guard_scope_rule in outbox_debt::linked_guard_scope_rule
}
pub fn check_outbox_debt_phase_rule(input: DebtPhaseEvidence) {
    let status = outbox_debt_phase(input);
    assert(status.is_ok() && input.settlement ==> input.phase is Settled);
    let pool = DebtPhaseEvidence { phase: DebtPhase::Settled, resolution: Resolution::Missing, class: DebtClass::PoolCleanup,
        sandbox_origin: true, source: false, reservation: false, successor: false, settlement: true };
    let confirmed = outbox_debt_phase(pool);
    assert(confirmed.is_ok());
    let no_receipt = outbox_debt_phase(DebtPhaseEvidence { settlement: false, ..pool });
    assert(no_receipt == Err(PhaseRefusal::Resolution)); // checks outbox_debt_phase_rule with outbox_debt_client::check_outbox_debt_phase_rule in outbox_debt::outbox_debt_phase_rule
}
}
