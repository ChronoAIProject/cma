use layer2_core::sandbox::agent_ledger_recovery::{
    ledger_recovery_plan_answers, ledger_recovery_plan_rule, ledger_recovery_plan_valid,
    LedgerRecoveryDispositionV1, LedgerRecoveryEvidence, LEDGER_RECOVERY_PLAN_FORMAT,
};
use vstd::prelude::*;

verus! {

pub fn check_ledger_recovery_plan() {
    use LedgerRecoveryDispositionV1::*;
    proof! {
        reveal_strlit("operation");
        reveal_strlit("old-sandbox");
        reveal_strlit("new-sandbox");
        reveal_strlit("old-agent");
        reveal_strlit("new-agent");
        reveal_strlit("consent");
        reveal_strlit("bad");
    }
    let binding = true;
    let identity = |value: &str| -> (accepted: bool) ensures accepted == (value@.len() > 0) { !value.is_empty() };
    let binding_valid = |value: &bool| -> (accepted: bool) ensures accepted == *value { *value };
    let receipts_valid = |receipts: [&str; 6]| -> (accepted: bool) ensures accepted == (receipts@[5]@ != "bad"@) {
        receipts[5] != "bad"
    };
    let retained = LedgerRecoveryEvidence {
        format: LEDGER_RECOVERY_PLAN_FORMAT, operation_id: "operation", binding: &binding,
        original_sandbox: "old-sandbox", source_agent: "old-agent", source_revision: 1,
        command_lane_revision: 2, receipts: ["failure", "attempt", "backup", "salvage", "source", "consent"],
        disposition: MigrateToNewResources, successor: Some(("new-sandbox", "new-agent")),
    };
    let same_sandbox = LedgerRecoveryEvidence { successor: Some(("old-sandbox", "new-agent")), ..retained };
    let same_agent = LedgerRecoveryEvidence { successor: Some(("new-sandbox", "old-agent")), ..retained };
    let no_successor = LedgerRecoveryEvidence { successor: None, ..retained };
    let unwanted_successor = LedgerRecoveryEvidence { disposition: SameAgentRetry, ..retained };
    let preserved = LedgerRecoveryEvidence { disposition: PreserveHeld, successor: None, ..retained };
    let old_revision = LedgerRecoveryEvidence { command_lane_revision: 0, ..retained };
    let wrong_receipts = LedgerRecoveryEvidence { receipts: ["failure", "attempt", "backup", "salvage", "source", "bad"], ..retained };
    let valid = ledger_recovery_plan_valid(&retained, identity, binding_valid, receipts_valid);
    let reused_sandbox = ledger_recovery_plan_valid(&same_sandbox, identity, binding_valid, receipts_valid);
    let reused_agent = ledger_recovery_plan_valid(&same_agent, identity, binding_valid, receipts_valid);
    let missing = ledger_recovery_plan_valid(&no_successor, identity, binding_valid, receipts_valid);
    let unexpected = ledger_recovery_plan_valid(&unwanted_successor, identity, binding_valid, receipts_valid);
    let preserve = ledger_recovery_plan_valid(&preserved, identity, binding_valid, receipts_valid);
    let obsolete = ledger_recovery_plan_valid(&old_revision, identity, binding_valid, receipts_valid);
    let receipt_refused = ledger_recovery_plan_valid(&wrong_receipts, identity, binding_valid, receipts_valid);
    let expected = valid && !reused_sandbox && !reused_agent && !missing && !unexpected
        && preserve && !obsolete && !receipt_refused;
    assert(expected); // checks ledger_recovery_plan_rule with agent_ledger_recovery_validation_client::check_ledger_recovery_plan in agent_ledger_recovery::tests::migration_requires_explicit_distinct_successors_and_preserves_original_bytes
}

proof fn a_ledger_recovery_plan_has_one_answer<'a, Binding, CheckIdentity, CheckBinding, CheckReceipts>(
    evidence: &LedgerRecoveryEvidence<'a, Binding>, identity_valid: CheckIdentity,
    binding_valid: CheckBinding, receipt_digests_valid: CheckReceipts, one: bool, other: bool,
)
    where CheckIdentity: Fn(&'a str) -> bool, CheckBinding: FnOnce(&'a Binding) -> bool,
        CheckReceipts: FnOnce([&'a str; 6]) -> bool,
    requires
        ledger_recovery_plan_answers(evidence, identity_valid, binding_valid, receipt_digests_valid),
        ledger_recovery_plan_rule(evidence, identity_valid, binding_valid, receipt_digests_valid, one),
        ledger_recovery_plan_rule(evidence, identity_valid, binding_valid, receipt_digests_valid, other),
    ensures one == other,
{}

}
