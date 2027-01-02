verus! {

#[verifier::prophetic]
pub open spec fn ledger_recovery_header<'a, Binding, CheckIdentity: Fn(&'a str) -> bool, CheckBinding: FnOnce(&'a Binding) -> bool>(
    evidence: &LedgerRecoveryEvidence<'a, Binding>, identity_valid: CheckIdentity, binding_valid: CheckBinding,
) -> bool {
    evidence.format@ == LEDGER_RECOVERY_PLAN_FORMAT@
        && identity_valid.ensures((evidence.operation_id,), true)
        && binding_valid.ensures((evidence.binding,), true)
        && identity_valid.ensures((evidence.source_agent,), true)
        && evidence.source_revision != 0 && evidence.command_lane_revision != 0
}

#[verifier::prophetic]
pub open spec fn ledger_recovery_plan_answers<'a, Binding, CheckIdentity, CheckBinding, CheckReceipts>(
    evidence: &LedgerRecoveryEvidence<'a, Binding>, identity_valid: CheckIdentity,
    binding_valid: CheckBinding, receipt_digests_valid: CheckReceipts,
) -> bool
    where CheckIdentity: Fn(&'a str) -> bool, CheckBinding: FnOnce(&'a Binding) -> bool,
        CheckReceipts: FnOnce([&'a str; 6]) -> bool,
{
    evidence.format@ == LEDGER_RECOVERY_PLAN_FORMAT@ ==> {
        &&& ledger_validation_answer(identity_valid, evidence.operation_id)
        &&& (identity_valid.ensures((evidence.operation_id,), true)
            ==> ledger_validation_answer(binding_valid, evidence.binding))
        &&& (identity_valid.ensures((evidence.operation_id,), true) && binding_valid.ensures((evidence.binding,), true)
            ==> ledger_validation_answer(identity_valid, evidence.source_agent))
        &&& (ledger_recovery_header(evidence, identity_valid, binding_valid)
            ==> ledger_validation_answer(receipt_digests_valid, evidence.receipts))
        &&& (ledger_recovery_header(evidence, identity_valid, binding_valid)
            && receipt_digests_valid.ensures((evidence.receipts,), true)
            && evidence.disposition is MigrateToNewResources
            ==> (evidence.successor matches Some((sandbox, agent))
                ==> (ledger_validation_answer(identity_valid, sandbox)
                    && (identity_valid.ensures((sandbox,), true)
                        ==> ledger_validation_answer(identity_valid, agent)))))
    }
}

#[verifier::prophetic]
pub open spec fn ledger_recovery_plan_rule<'a, Binding, CheckIdentity, CheckBinding, CheckReceipts>(
    evidence: &LedgerRecoveryEvidence<'a, Binding>, identity_valid: CheckIdentity,
    binding_valid: CheckBinding, receipt_digests_valid: CheckReceipts, accepted: bool,
) -> bool
    where CheckIdentity: Fn(&'a str) -> bool, CheckBinding: FnOnce(&'a Binding) -> bool,
        CheckReceipts: FnOnce([&'a str; 6]) -> bool,
{
    use LedgerRecoveryDispositionV1::*;
    accepted == (ledger_recovery_header(evidence, identity_valid, binding_valid)
        && receipt_digests_valid.ensures((evidence.receipts,), true)
        && match (evidence.disposition, evidence.successor) {
            (MigrateToNewResources, Some((sandbox, agent))) => identity_valid.ensures((sandbox,), true)
                && identity_valid.ensures((agent,), true) && sandbox@ != evidence.original_sandbox@
                && agent@ != evidence.source_agent@,
            (PreserveHeld | SameAgentRetry, None) => true,
            _ => false,
        })
}

}
