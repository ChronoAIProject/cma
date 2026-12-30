use cma_core_store::agent_log_storage::write_plan::{
    gate_increment, gate_replacement, prepared_agent, prior_proof, PriorRevision,
};
use vstd::prelude::*;

verus! {

pub fn prior_proof_uses_strict_lexicographic_revisions(id: &str, generation: &str) {
    let plan = prior_proof(id, generation, 8, 12);
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.incarnation.0@ == "head.incarnation"@ && plan.incarnation.1@ == generation@
        && plan.either@ == "$or"@
        && (plan.branches@[0] matches PriorRevision::EarlierHead { comparison, head }
            && head.0@ == "head.revision"@ && head.1 == 8 && comparison@ == "$lt"@)
        && (plan.branches@[1] matches PriorRevision::SameHeadEarlierAgent { head, comparison, agent }
            && head.0@ == "head.revision"@ && head.1 == 8
            && agent.0@ == "agent_revision"@ && agent.1 == 12 && comparison@ == "$lt"@);
    assert(exact); // checks agent_log_prior_proof_fence with agent_log_write_plan_client::prior_proof_uses_strict_lexicographic_revisions in agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
}

pub fn prepared_agent_writes_only_its_observed_head(id: &str, generation: &str) {
    let plan = prepared_agent(id, generation, 12, 7);
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.incarnation.0@ == "agent_log_incarnation"@ && plan.incarnation.1@ == generation@
        && plan.agent_revision.0@ == "revision"@ && plan.agent_revision.1 == 12
        && plan.head_revision.0@ == "agent_log_head_revision"@ && plan.head_revision.1 == 7
        && plan.update@ == "$set"@;
    assert(exact); // checks agent_log_prepared_agent_fence with agent_log_write_plan_client::prepared_agent_writes_only_its_observed_head in agent_log_strand_c::prepared_active_proof_preserves_existing_evidence_and_the_aggregate_fence
}

pub fn operator_replacement_matches_the_observed_gate(id: &str) {
    let plan = gate_replacement(id, 5, 19);
    let ghost exact = plan.collection@ == "agent_log_gates"@
        && plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.revision.0@ == "revision"@ && plan.revision.1 == 5
        && plan.admission.0@ == "admission_fence"@ && plan.admission.1 == 19;
    assert(exact); // checks agent_log_gate_replacement with agent_log_write_plan_client::operator_replacement_matches_the_observed_gate in agent_log_strand_c::agent_log_gate_write_plans_keep_distinct_filters
}

pub fn admission_increments_only_an_enabled_gate(id: &str) {
    let plan = gate_increment(id, 5, 19);
    let ghost exact = plan.fence.collection@ == "agent_log_gates"@
        && plan.fence.identity.0@ == "_id"@ && plan.fence.identity.1@ == id@
        && plan.fence.format.1 == 1 && plan.fence.revision.1 == 5
        && plan.policy.0@ == "policy.enabled"@ && plan.policy.1
        && plan.update@ == "$inc"@ && plan.delta == 1;
    assert(exact); // checks agent_log_gate_increment with agent_log_write_plan_client::admission_increments_only_an_enabled_gate in agent_log_strand_c::agent_log_gate_write_plans_keep_distinct_filters
}

}
