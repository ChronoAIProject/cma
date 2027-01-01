use cma_core_store::agent_log_storage::complete_scan::rules::{
    quarantine_action, AuditStage, Failure, IntegrityFailurePolicy,
};
use vstd::prelude::*;

verus! {

pub fn only_the_audits_own_permitted_failures_can_quarantine() {
    let prefix = quarantine_action(IntegrityFailurePolicy::Quarantine, Failure::Corrupt, AuditStage::TrustedPrefix);
    let prefix_conflict = quarantine_action(IntegrityFailurePolicy::Quarantine, Failure::Conflict, AuditStage::TrustedPrefix);
    let structural = AuditStage::Structural { visitor_failed: false };
    let conflict = quarantine_action(IntegrityFailurePolicy::Quarantine, Failure::Conflict, structural);
    let refused_policy = quarantine_action(IntegrityFailurePolicy::ReportOnly, Failure::Corrupt, AuditStage::TrustedPrefix);
    let refused_visitor = quarantine_action(IntegrityFailurePolicy::Quarantine, Failure::Corrupt, AuditStage::Structural { visitor_failed: true });
    let unclassified = quarantine_action(IntegrityFailurePolicy::Quarantine, Failure::Other, AuditStage::Structural { visitor_failed: false });
    assert(prefix && !prefix_conflict && conflict && !refused_policy && !refused_visitor && !unclassified); // checks complete_scan_quarantine_rule with agent_log_complete_scan_client::only_the_audits_own_permitted_failures_can_quarantine in agent_log_strand_c::legacy_audit_quarantine_admission_keeps_original_failure_classes
}

}
