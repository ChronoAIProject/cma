use cma_ops::segment_operator_authority_rules::SegmentAccess;
use cma_ops::segment_operator_execution_rules::*;
use cma_ops::segment_operator_parse_rules::SegmentOperation;
use vstd::prelude::*;

verus! {

pub fn check_segment_operator_deadline() {
    let deadline = segment_operator_deadline();
    assert(deadline.seconds == 45 && deadline.refusal@ == "operator deadline; inspect the same audit ID or gate revision before retry"@); // checks segment_operator_deadline_rule as segment_operator_deadline_rule with segment_operator_execution_client::check_segment_operator_deadline in segment_operator_execution_boundary::operator_deadline_and_refusals_keep_retry_guidance
}

pub fn check_segment_operator_audit_effect() {
    let cancel = segment_operator_audit_effect(OperatorAuditAction::Cancel);
    assert(cancel matches OperatorAuditEffect::RunUnit { cancel, label } && cancel && label@ == "audit_cancel"@); // checks segment_operator_audit_effect_rule as segment_operator_audit_effect_rule with segment_operator_execution_client::check_segment_operator_audit_effect in segment_operator_execution_boundary::audit_effect_keeps_action_and_label
}

pub fn check_segment_operator_preflight(legacy_agent: String, audit_agent: String, id: String, gate: u64) {
    let ghost original_legacy_agent = legacy_agent;
    let ghost original_audit_agent = audit_agent;
    let ghost original_id = id;
    let legacy = segment_operator_preflight::<u64>(SegmentOperation::LegacyAnswer { agent: legacy_agent, sequence: 7 });
    let role = segment_operator_preflight::<u64>(SegmentOperation::Role(SegmentAccess::GateRead));
    let gate_plan = segment_operator_preflight(SegmentOperation::Gate(gate));
    let audit = segment_operator_preflight::<u64>(SegmentOperation::Audit {
        action: OperatorAuditAction::Install, agent: audit_agent, id,
    });
    let ghost legacy_exact = (&legacy) matches OperatorPreflight::Connect {
        selection_seconds: 5, connect_seconds: 5,
        effect: OperatorEffect::LegacyAnswer { agent: kept, sequence: 7, label },
    } && *kept == original_legacy_agent && label@ == "legacy_answer_prepare"@;
    let ghost role_exact = role matches OperatorPreflight::PrintRole(retained) && retained is GateRead;
    let ghost gate_exact = gate_plan matches OperatorPreflight::Connect {
        effect: OperatorEffect::Segments(OperatorSegmentEffect::Gate(kept)), ..
    } && kept == gate;
    let ghost audit_exact = (&audit) matches OperatorPreflight::Connect {
        effect: OperatorEffect::Segments(OperatorSegmentEffect::Audit { agent: kept, id: kept_id, .. }), ..
    } && *kept == original_audit_agent && *kept_id == original_id;
    assert(legacy_exact && role_exact && gate_exact && audit_exact); // checks segment_operator_preflight_rule as segment_operator_preflight_rule with segment_operator_execution_client::check_segment_operator_preflight in segment_operator_execution_boundary::operator_preflight_keeps_role_targets_and_connection_budget
}

pub fn check_segment_operator_schema_ready() {
    let ready = segment_operator_schema_ready(OperatorSchema::Segments, 0);
    let incomplete = segment_operator_schema_ready(OperatorSchema::LegacyAnswer, 1);
    assert(ready is Ok && (incomplete matches Err(message) && message@ == "legacy answer preparation requires its completed schema migration"@)); // checks segment_operator_schema_ready_rule as segment_operator_schema_ready_rule with segment_operator_execution_client::check_segment_operator_schema_ready in segment_operator_execution_boundary::every_operator_schema_requires_zero_pending
}

pub fn check_segment_operator_legacy_failure() {
    let result = segment_operator_legacy_failure(OperatorLegacyFailure::SequenceConflict);
    assert(result@ == "legacy answer source could not be verified"@); // checks segment_operator_legacy_failure_rule as segment_operator_legacy_failure_rule with segment_operator_execution_client::check_segment_operator_legacy_failure in segment_operator_execution_boundary::operator_deadline_and_refusals_keep_retry_guidance
}

}
