use cma_core_store::agent_worker_transaction::retry_audit::telemetry::rules::*;
use vstd::prelude::*;

verus! {

fn every_decision_has_its_own_label() {
    let disabled = decision_label(ReadDecision::FlagDisabled);
    let excluded = decision_label(ReadDecision::CohortExcluded);
    let full = decision_label(ReadDecision::FullRequired);
    let due = decision_label(ReadDecision::AuditDue);
    let proof_read = decision_label(ReadDecision::Proof);
    let fallback = decision_label(ReadDecision::ProofFallback);
    let failed = decision_label(ReadDecision::ProofError);
    let reused = decision_label(ReadDecision::ConflictReuse);
    let marker = decision_label(ReadDecision::MarkerConflict);
    assert(disabled@ == "flag_disabled"@ && excluded@ == "cohort_excluded"@ && full@ == "full_required"@ && due@ == "audit_due"@ && proof_read@ == "proof"@ && fallback@ == "proof_fallback"@ && failed@ == "proof_error"@ && reused@ == "conflict_reuse"@ && marker@ == "marker_conflict"@); // checks decision_label_rule with retry_audit_telemetry_client::every_decision_has_its_own_label in retry_audit_telemetry::settlement_decisions_are_fixed_labels_and_exclude_other_callers
}

fn every_outcome_has_its_own_label() {
    let full = outcome_label(Verification::CompletedFull);
    let skipped = outcome_label(Verification::SkippedProof);
    let reused = outcome_label(Verification::SkippedConflictReuse);
    assert(full@ == "completed_full"@ && skipped@ == "skipped_proof"@ && reused@ == "skipped_conflict_reuse"@); // checks outcome_label_rule with retry_audit_telemetry_client::every_outcome_has_its_own_label in retry_audit_telemetry::an_audit_outcome_is_counted_under_the_step_of_its_reader
}

fn a_close_retry_names_its_switch_and_cohort() {
    let both = close_labels(true, true);
    let cohort = close_labels(false, true);
    let switch = close_labels(true, false);
    assert(both.0@ == "on"@ && both.1@ == "included"@ && cohort.0@ == "off"@ && cohort.1@ == "included"@ && switch.0@ == "on"@ && switch.1@ == "excluded"@); // checks close_labels_rule with retry_audit_telemetry_client::a_close_retry_names_its_switch_and_cohort in retry_audit_telemetry::close_retry_exports_empty_exposure_and_separate_verification_decisions
}

fn only_a_settlement_counts_its_reads(name: &str) {
    let settlement = settlement_step(WorkerStep::CapacitySettlement(name));
    let other = settlement_step(WorkerStep::Other(name));
    assert(settlement == Some(name) && other is None); // checks settlement_step_rule with retry_audit_telemetry_client::only_a_settlement_counts_its_reads in retry_audit_telemetry::settlement_decisions_are_fixed_labels_and_exclude_other_callers
}

fn every_reader_has_its_step(name: &str) {
    let settlement = step_name(WorkerStep::CapacitySettlement(name));
    let other = step_name(WorkerStep::Other(name));
    assert(settlement == name && other == name); // checks step_name_rule with retry_audit_telemetry_client::every_reader_has_its_step in retry_audit_telemetry::an_audit_outcome_is_counted_under_the_step_of_its_reader
}

fn a_refused_proof_has_one_reason(value: &u64) {
    let current = ProofPosition { head_seq: 7, revision: 3 };
    let absent = fallback_reason::<u64>(None, None, current);
    let unknown = fallback_reason(Some(value), None, current);
    let behind = fallback_reason(Some(value), Some(ProofPosition { head_seq: 6, revision: 3 }), current);
    let rebound = fallback_reason(Some(value), Some(ProofPosition { head_seq: 7, revision: 2 }), current);
    let exact = fallback_reason(Some(value), Some(current), current);
    assert(absent@ == "missing"@ && unknown@ == "unsupported"@ && behind@ == "stale"@ && rebound@ == "stale"@ && exact@ == "untrusted"@); // checks fallback_reason_rule with retry_audit_telemetry_client::a_refused_proof_has_one_reason in retry_audit_telemetry::a_refused_proof_is_named_by_what_was_stored
}

}
