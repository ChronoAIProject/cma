use cma_core_store::sandbox_storage::retirement_prefetch::rules::{
    migrated_debt_matches, prefetch_agent_evidence, prefetch_agent_field, prefetch_batch_evidence,
    prefetch_batch_field, prefetch_scope, prefetched_audit_applies, AgentField, BatchField,
    MigratedDebt, MissingEvidence,
};
use vstd::prelude::*;

verus! {
    pub fn check_prefetch_batch_field(name: &str) {
        proof {
            reveal_strlit("agents");
            reveal_strlit("sandbox");
        }
        let field = prefetch_batch_field(name);
        let agents = prefetch_batch_field("agents");
        let sandbox = prefetch_batch_field("sandbox");
        assert((field == BatchField::Agents ==> name@ == "agents"@) && agents == BatchField::Agents && sandbox == BatchField::Batch); // checks prefetch_batch_field_rule as retirement_prefetch_batch_field with retirement_prefetch_client::check_prefetch_batch_field in retirement_prefetch::prefetch_routes_only_the_exact_field_names
    }

    pub fn check_prefetch_agent_field(name: &str) {
        proof {
            reveal_strlit("legacy_log_tail");
            reveal_strlit("record");
        }
        let field = prefetch_agent_field(name);
        let tails = prefetch_agent_field("legacy_log_tail");
        let record = prefetch_agent_field("record");
        assert((field == AgentField::LogTails ==> name@ == "legacy_log_tail"@) && tails == AgentField::LogTails && record == AgentField::Record); // checks prefetch_agent_field_rule as retirement_prefetch_agent_field with retirement_prefetch_client::check_prefetch_agent_field in retirement_prefetch::prefetch_routes_only_the_exact_field_names
    }

    pub fn check_prefetch_agent_evidence(id: u64, tails: u64) {
        let complete = prefetch_agent_evidence(Some(id), Some(tails));
        let no_id = prefetch_agent_evidence(None::<u64>, Some(tails));
        let no_tails = prefetch_agent_evidence(Some(id), None::<u64>);
        let neither = prefetch_agent_evidence(None::<u64>, None::<u64>);
        assert(complete == Ok::<(u64, u64), MissingEvidence>((id, tails)) && no_id == Err::<(u64, u64), MissingEvidence>(MissingEvidence::AgentId) && no_tails == Err::<(u64, u64), MissingEvidence>(MissingEvidence::LogTails) && neither == Err::<(u64, u64), MissingEvidence>(MissingEvidence::AgentId)); // checks prefetch_agent_evidence_rule as retirement_prefetch_agent_evidence with retirement_prefetch_client::check_prefetch_agent_evidence in retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
    }

    pub fn check_prefetch_batch_evidence(agents: u64) {
        let present = prefetch_batch_evidence(Some(agents));
        let absent = prefetch_batch_evidence(None::<u64>);
        assert(present == Ok::<u64, MissingEvidence>(agents) && absent == Err::<u64, MissingEvidence>(MissingEvidence::Agents)); // checks prefetch_batch_evidence_rule as retirement_prefetch_batch_evidence with retirement_prefetch_client::check_prefetch_batch_evidence in retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
    }

    pub fn a_list_at_its_limit_is_not_used() {
        let empty = prefetch_scope(0, 0, true, true);
        let largest = prefetch_scope(63, 127, false, true);
        let many_agents = prefetch_scope(64, 0, true, true);
        let many_commands = prefetch_scope(0, 128, true, false);
        let ghost exact = empty.log_tails && empty.commands && empty.segmented && empty.active_proofs
            && largest.log_tails && largest.commands && !largest.segmented && !largest.active_proofs
            && !many_agents.log_tails && !many_agents.commands && !many_agents.segmented && !many_agents.active_proofs
            && many_commands.log_tails && !many_commands.commands && many_commands.segmented && !many_commands.active_proofs;
        assert(exact); // checks prefetch_scope_rule with retirement_prefetch_client::a_list_at_its_limit_is_not_used in retirement_prefetch::a_list_at_its_limit_is_not_used
    }

    pub fn only_the_unscoped_predecessor_debt_matches() {
        proof {
            reveal_strlit("a1");
            reveal_strlit("a2");
            reveal_strlit("a3");
            reveal_strlit("b4");
            assert("a1"@[0] != "b4"@[0] && "a2"@[0] != "b4"@[0] && "a3"@[0] != "b4"@[0]);
        }
        let keys = ["a1", "a2", "a3"];
        let debt = MigratedDebt { id: Some("a3"), fence: Some(7), names_operation: false, names_resource: false };
        let same = migrated_debt_matches(debt, keys, 7);
        let other_fence = migrated_debt_matches(debt, keys, 8);
        let foreign = migrated_debt_matches(MigratedDebt { id: Some("b4"), ..debt }, keys, 7);
        let operation = migrated_debt_matches(MigratedDebt { names_operation: true, ..debt }, keys, 7);
        let resource = migrated_debt_matches(MigratedDebt { names_resource: true, ..debt }, keys, 7);
        let unfenced = migrated_debt_matches(MigratedDebt { fence: None, ..debt }, keys, 7);
        assert(same && !other_fence && !foreign && !operation && !resource && !unfenced); // checks migrated_debt_matches_rule with retirement_prefetch_client::only_the_unscoped_predecessor_debt_matches in retirement_prefetch::only_the_unscoped_predecessor_debt_matches
    }

    pub fn an_audit_belongs_to_its_incarnation() {
        proof {
            reveal_strlit("i1");
            reveal_strlit("i2");
            assert("i1"@[1] != "i2"@[1]);
        }
        let own = prefetched_audit_applies(Some("i1"), "i1");
        let other = prefetched_audit_applies(Some("i2"), "i1");
        let unnamed = prefetched_audit_applies(None, "i1");
        assert(own && !other && !unnamed); // checks prefetched_audit_applies_rule with retirement_prefetch_client::an_audit_belongs_to_its_incarnation in retirement_prefetch::only_the_audit_of_the_same_incarnation_is_taken
    }
}
