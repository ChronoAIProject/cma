use cma_core_store::sandbox_storage::retirement_prefetch::rules::{missing_evidence_text, prefetch_agent_evidence, prefetch_agent_field, prefetch_batch_evidence, prefetch_batch_field,
    AgentField, BatchField, MissingEvidence,};
use cma_core_store::sandbox_storage::retirement_prefetch::rules::{
    migrated_debt_matches, MigratedDebtFence, MigratedDebtRow,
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

    pub fn check_missing_evidence_text() {
        let id = missing_evidence_text(MissingEvidence::AgentId);
        let tail = missing_evidence_text(MissingEvidence::LogTails);
        let agents = missing_evidence_text(MissingEvidence::Agents);
        assert(id@ == "missing retirement prefetch agent _id"@ && tail@ == "missing retirement prefetch legacy_log_tail"@ && agents@ == "missing retirement prefetch agents"@); // checks missing_evidence_text_rule with retirement_prefetch_client::check_missing_evidence_text in retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
    }

    pub fn check_prefetch_batch_evidence(agents: u64) {
        let present = prefetch_batch_evidence(Some(agents));
        let absent = prefetch_batch_evidence(None::<u64>);
        assert(present == Ok::<u64, MissingEvidence>(agents) && absent == Err::<u64, MissingEvidence>(MissingEvidence::Agents)); // checks prefetch_batch_evidence_rule as retirement_prefetch_batch_evidence with retirement_prefetch_client::check_prefetch_batch_evidence in retirement_prefetch::raw_prefetch_keeps_log_tail_bytes_and_refusal_order
    }

    pub fn check_migrated_debt_matches() {
        proof {
            reveal_strlit("credential");
            reveal_strlit("channel");
            reveal_strlit("home");
            reveal_strlit("foreign");
        }
        let row = MigratedDebtRow {
            fence: MigratedDebtFence::Int32(17),
            op_id_present: false,
            resource_id_present: false,
            resource_kind_present: false,
            key: Some("credential"),
        };
        let keys = ["credential", "channel", "home"];
        let typed = migrated_debt_matches(MigratedDebtRow { resource_kind_present: true, ..row }, keys, 17);
        assert(!typed); // checks migrated_debt_matches_rule as migrated_debt_matches with retirement_prefetch_client::check_migrated_debt_matches in retirement_prefetch::migrated_debt_checks_the_raw_fence_tags_and_full_key_set
        let narrow = migrated_debt_matches(row, keys, 17);
        let wide = migrated_debt_matches(MigratedDebtRow {
            fence: MigratedDebtFence::Int64(17), key: Some("channel"), ..row
        }, keys, 17);
        let home = migrated_debt_matches(MigratedDebtRow { key: Some("home"), ..row }, keys, 17);
        let operation = migrated_debt_matches(MigratedDebtRow { op_id_present: true, ..row }, keys, 17);
        let resource = migrated_debt_matches(MigratedDebtRow { resource_id_present: true, ..row }, keys, 17);
        let unsupported = migrated_debt_matches(MigratedDebtRow { fence: MigratedDebtFence::Other, ..row }, keys, 17);
        let missing = migrated_debt_matches(MigratedDebtRow { key: None, ..row }, keys, 17);
        let foreign = migrated_debt_matches(MigratedDebtRow { key: Some("foreign"), ..row }, keys, 17);
        let other_fence = migrated_debt_matches(row, keys, 18);
        assert(narrow && wide && home);
        assert(!operation && !resource && !unsupported && !missing && !foreign && !other_fence);
    }
}
