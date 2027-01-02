verus! {

#[verifier::prophetic]
pub open spec fn ledger_validation_answer<T, F: FnOnce(T) -> bool>(check: F, value: T) -> bool {
    check.requires((value,)) && (check.ensures((value,), true) == !check.ensures((value,), false))
}

#[verifier::prophetic]
pub open spec fn ledger_maintenance_record_answers<'a, Binding, CheckBinding, CheckPlan, CheckReceipts>(
    evidence: &LedgerMaintenanceEvidence<'a, Binding>, binding_valid: CheckBinding,
    plan_digest_valid: CheckPlan, receipt_digests_valid: CheckReceipts,
) -> bool
    where CheckBinding: FnOnce(&'a Binding) -> bool, CheckPlan: FnOnce(&'a str) -> bool,
        CheckReceipts: FnOnce([Option<&'a str>; 3]) -> bool,
{
    evidence.format@ == LEDGER_MAINTENANCE_FORMAT@ ==> {
        &&& ledger_validation_answer(binding_valid, evidence.binding)
        &&& (binding_valid.ensures((evidence.binding,), true)
            ==> ledger_validation_answer(plan_digest_valid, evidence.plan_sha256))
        &&& (binding_valid.ensures((evidence.binding,), true)
            && plan_digest_valid.ensures((evidence.plan_sha256,), true) && evidence.record_revision != 0
            ==> ledger_validation_answer(receipt_digests_valid, evidence.receipts))
    }
}

pub open spec fn ledger_maintenance_has_phase_receipts(phase: LedgerMaintenancePhaseV1, receipts: Seq<Option<&str>>) -> bool {
    use LedgerMaintenancePhaseV1::*;
    &&& (phase is Excluded || phase is BackedUp || phase is Applying || phase is HeldVerified
        || phase is Released || phase is RestoreHeld ==> receipts[0] is Some)
    &&& (phase is BackedUp || phase is Applying || phase is HeldVerified || phase is Released
        || phase is RestoreHeld ==> receipts[1] is Some)
    &&& ((phase is Released) == (receipts[2] is Some))
}

#[verifier::prophetic]
pub open spec fn ledger_maintenance_record_rule<'a, Binding, CheckBinding, CheckPlan, CheckReceipts>(
    evidence: &LedgerMaintenanceEvidence<'a, Binding>, binding_valid: CheckBinding,
    plan_digest_valid: CheckPlan, receipt_digests_valid: CheckReceipts, accepted: bool,
) -> bool
    where CheckBinding: FnOnce(&'a Binding) -> bool, CheckPlan: FnOnce(&'a str) -> bool,
        CheckReceipts: FnOnce([Option<&'a str>; 3]) -> bool,
{
    accepted == (evidence.format@ == LEDGER_MAINTENANCE_FORMAT@
        && binding_valid.ensures((evidence.binding,), true)
        && plan_digest_valid.ensures((evidence.plan_sha256,), true)
        && evidence.record_revision != 0
        && receipt_digests_valid.ensures((evidence.receipts,), true)
        && ledger_maintenance_has_phase_receipts(evidence.phase, evidence.receipts@))
}

}
