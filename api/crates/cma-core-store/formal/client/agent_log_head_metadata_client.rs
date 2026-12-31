use cma_core_store::agent_log_segments::reads::metadata::head::{
    audit_plan, creation_plan, head_decision, seal_plan, AuditObservation, CreationPlan, HeadIdentity,
};
use vstd::prelude::*;

verus! {

fn audit_read_distinguishes_absence_exact_and_foreign() {
    proof {
        reveal_strlit("incarnation");
        reveal_strlit("old");
    }
    let current = audit_plan("incarnation", AuditObservation::Record(Some("incarnation")));
    let foreign = audit_plan("incarnation", AuditObservation::Record(Some("old")));
    let absent = audit_plan("incarnation", AuditObservation::Absent);
    let malformed = audit_plan("incarnation", AuditObservation::Record(None));
    assert(current is Quarantined && foreign is Read && absent is Clear && malformed is Read); // checks captured_metadata_audit_rule with audit_read_distinguishes_absence_exact_and_foreign in agent_log_head_metadata::captured_audit_precedes_head_and_capacity_checks
}

fn head_authority_precedes_capacity_and_uses_both_caps() {
    let stale = head_decision(expected_head(), observed_head(3), 2, 100, Some((1, 50)));
    let too_large = head_decision(expected_head(), observed_head(4), 1, 100, Some((1, 50)));
    let too_many = head_decision(expected_head(), observed_head(4), 2, 50, Some((1, 50)));
    let current = head_decision(expected_head(), observed_head(4), 1, 50, Some((1, 50)));
    assert(stale is Foreign && too_large is Capacity && too_many is Capacity && current is Current); // checks captured_metadata_head_rule with head_authority_precedes_capacity_and_uses_both_caps in agent_log_head_metadata::captured_audit_precedes_head_and_capacity_checks
}

fn expected_head() -> (result: HeadIdentity<'static, u64>)
    ensures result.agent@ == "agent"@, result.incarnation@ == "incarnation"@,
            result.revision == 4, result.sequence == 7,
{
    HeadIdentity { agent: "agent", incarnation: "incarnation", revision: 4, sequence: 7 }
}

fn observed_head(revision: i64) -> (result: HeadIdentity<'static, i64>)
    ensures result.agent@ == "agent"@, result.incarnation@ == "incarnation"@,
            result.revision == revision, result.sequence == 7,
{
    HeadIdentity { agent: "agent", incarnation: "incarnation", revision, sequence: 7 }
}

fn empty_seal_inventory_only_answers_the_first_ordinal() {
    let first = seal_plan(None, true, 0);
    let later = seal_plan(None, true, 1);
    let prefetched = seal_plan(Some(true), true, 0);
    assert(first is Clear && later is Read && prefetched is Unexpected); // checks captured_metadata_seals_rule with empty_seal_inventory_only_answers_the_first_ordinal in agent_log_head_metadata::captured_audit_precedes_head_and_capacity_checks
}

fn creation_read_uses_the_exact_prefetch_for_a_nonempty_unsealed_head() {
    let loaded = creation_plan(0, 1, Some(Some(7u64)));
    let absent = creation_plan(0, 1, Some(None::<u64>));
    let to_read = creation_plan(0, 1, None::<Option<u64>>);
    let sealed = creation_plan(1, 2, None::<Option<u64>>);
    assert((loaded matches CreationPlan::Validate(7)) && absent is Missing && to_read is Read && sealed is Skip); // checks captured_metadata_creation_rule with creation_read_uses_the_exact_prefetch_for_a_nonempty_unsealed_head in agent_log_head_metadata::captured_audit_precedes_head_and_capacity_checks
}

}
