use layer2_core::sandbox::ledger_maintenance::{
    ledger_maintenance_record_answers, ledger_maintenance_record_rule, ledger_maintenance_record_valid,
    LedgerMaintenanceEvidence, LedgerMaintenancePhaseV1, LEDGER_MAINTENANCE_FORMAT,
};
use vstd::prelude::*;

verus! {

pub fn check_ledger_maintenance_record() {
    use LedgerMaintenancePhaseV1::*;
    let binding = true;
    let binding_valid = |value: &bool| -> (accepted: bool) ensures accepted == *value { *value };
    let plan_valid = |digest: &str| -> (accepted: bool) ensures accepted == (digest@ == "plan"@) { digest == "plan" };
    let receipts_valid = |receipts: [Option<&str>; 3]| -> (accepted: bool)
        ensures accepted == !(receipts@[2] matches Some(value) && value@ == "refused"@)
    { !matches!(receipts[2], Some(value) if value == "refused") };
    let original = LedgerMaintenanceEvidence {
        format: LEDGER_MAINTENANCE_FORMAT, binding: &binding, plan_sha256: "plan",
        record_revision: 1, phase: Released, receipts: [Some("authority"), Some("backup"), Some("release")],
    };
    let missing_authority = LedgerMaintenanceEvidence {
        phase: Excluded, receipts: [None, None, None], ..original
    };
    let missing_backup = LedgerMaintenanceEvidence {
        receipts: [Some("authority"), None, Some("release")], ..original
    };
    let premature_release = LedgerMaintenanceEvidence { phase: HeldVerified, ..original };
    let old_revision = LedgerMaintenanceEvidence { record_revision: 0, ..original };
    let wrong_plan = LedgerMaintenanceEvidence { plan_sha256: "unknown", ..original };
    let bad_receipt = LedgerMaintenanceEvidence {
        receipts: [Some("authority"), Some("backup"), Some("refused")], ..original
    };
    let accepted = ledger_maintenance_record_valid(&original, binding_valid, plan_valid, receipts_valid);
    let no_authority = ledger_maintenance_record_valid(&missing_authority, binding_valid, plan_valid, receipts_valid);
    let no_backup = ledger_maintenance_record_valid(&missing_backup, binding_valid, plan_valid, receipts_valid);
    let early_release = ledger_maintenance_record_valid(&premature_release, binding_valid, plan_valid, receipts_valid);
    let obsolete = ledger_maintenance_record_valid(&old_revision, binding_valid, plan_valid, receipts_valid);
    let plan_refused = ledger_maintenance_record_valid(&wrong_plan, binding_valid, plan_valid, receipts_valid);
    let receipt_refused = ledger_maintenance_record_valid(&bad_receipt, binding_valid, plan_valid, receipts_valid);
    let expected = accepted && !no_authority && !no_backup && !early_release && !obsolete
        && !plan_refused && !receipt_refused;
    assert(expected); // checks ledger_maintenance_record_rule with ledger_maintenance_validation_client::check_ledger_maintenance_record in ledger_maintenance::tests::maintenance_record_requires_exact_phase_receipt_presence
}

proof fn a_ledger_maintenance_record_has_one_answer<'a, Binding, CheckBinding, CheckPlan, CheckReceipts>(
    evidence: &LedgerMaintenanceEvidence<'a, Binding>, binding_valid: CheckBinding,
    plan_digest_valid: CheckPlan, receipt_digests_valid: CheckReceipts, one: bool, other: bool,
)
    where CheckBinding: FnOnce(&'a Binding) -> bool, CheckPlan: FnOnce(&'a str) -> bool,
        CheckReceipts: FnOnce([Option<&'a str>; 3]) -> bool,
    requires
        ledger_maintenance_record_answers(evidence, binding_valid, plan_digest_valid, receipt_digests_valid),
        ledger_maintenance_record_rule(evidence, binding_valid, plan_digest_valid, receipt_digests_valid, one),
        ledger_maintenance_record_rule(evidence, binding_valid, plan_digest_valid, receipt_digests_valid, other),
    ensures one == other,
{}

}
