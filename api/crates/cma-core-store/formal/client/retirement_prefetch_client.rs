use cma_core_store::sandbox_storage::retirement_prefetch::rules::{
    claim_evidence, first_row, migrated_debt_held, migrated_debt_matches, migrated_debt_matches_rule, missing_evidence_text, prefetch_agent_evidence, prefetch_agent_field,
    prefetch_batch_evidence, prefetch_batch_field, prefetch_scope, prefetched_audit_applies, prefetched_audit_position,
    requested_lookups, single_prefetch_row, usable_part, AgentField, BatchField, BatchPart, MigratedDebt, MissingEvidence,
    SecondSandbox,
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

    pub fn a_second_sandbox_row_is_refused(row: u64) {
        let gone = single_prefetch_row(None::<u64>, false);
        let one = single_prefetch_row(Some(row), false);
        let two = single_prefetch_row(Some(row), true);
        let ghost exact = gone == Ok::<Option<u64>, SecondSandbox>(None) && one == Ok::<Option<u64>, SecondSandbox>(Some(row))
            && two is Err;
        assert(exact); // checks single_prefetch_row_rule with retirement_prefetch_client::a_second_sandbox_row_is_refused in retirement_prefetch::the_claim_and_its_account_are_read_together
    }

    pub fn a_claim_is_looked_up_with_its_account(claim: u64, segmented: bool, active: bool) {
        let claimed = requested_lookups(Some(claim), segmented, active);
        let unclaimed = requested_lookups(None::<u64>, false, true);
        let ghost exact = claimed.claim_and_account == Some(claim) && claimed.segmented == segmented
            && claimed.active_proofs == (segmented && active)
            && unclaimed.claim_and_account is None && !unclaimed.segmented && !unclaimed.active_proofs;
        assert(exact); // checks requested_lookups_rule with retirement_prefetch_client::a_claim_is_looked_up_with_its_account in retirement_prefetch::optional_lookups_follow_the_request
    }

    pub fn a_deletion_row_means_that_the_account_is_erasing(row: u64, deletions: Vec<u8>) {
        let ghost rows = deletions@.len();
        let claimed = claim_evidence(Some((Some(row), deletions)));
        let unread = claim_evidence(None::<(Option<u64>, Vec<u8>)>);
        let ghost exact = claimed.operation_claim == Some(row) && claimed.account_erasing == (rows > 0)
            && unread.operation_claim is None && !unread.account_erasing;
        assert(exact); // checks claim_evidence_rule with retirement_prefetch_client::a_deletion_row_means_that_the_account_is_erasing in retirement_prefetch::the_claim_and_its_account_are_read_together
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
        let debt = MigratedDebt { id: Some("a3"), fence: Some(7), names_operation: false, names_resource_id: false, names_resource_kind: false };
        let same = migrated_debt_matches(debt, keys, 7);
        let other_fence = migrated_debt_matches(debt, keys, 8);
        let foreign = migrated_debt_matches(MigratedDebt { id: Some("b4"), ..debt }, keys, 7);
        let operation = migrated_debt_matches(MigratedDebt { names_operation: true, ..debt }, keys, 7);
        let resource = migrated_debt_matches(MigratedDebt { names_resource_id: true, ..debt }, keys, 7);
        let resource_kind = migrated_debt_matches(MigratedDebt { names_resource_kind: true, ..debt }, keys, 7);
        let unfenced = migrated_debt_matches(MigratedDebt { fence: None, ..debt }, keys, 7);
        assert(same && !other_fence && !foreign && !operation && !resource && !resource_kind && !unfenced); // checks migrated_debt_matches_rule with retirement_prefetch_client::only_the_unscoped_predecessor_debt_matches in retirement_prefetch::only_the_unscoped_predecessor_debt_matches
    }

    pub fn every_row_is_searched_for_a_migrated_debt(own: MigratedDebt<'_>, other: MigratedDebt<'_>, keys: [&str; 3])
        requires
            migrated_debt_matches_rule(own, keys, 7, true),
            migrated_debt_matches_rule(other, keys, 7, false),
    {
        let last: [MigratedDebt<'_>; 2] = [other, own];
        let first: [MigratedDebt<'_>; 2] = [own, other];
        let foreign: [MigratedDebt<'_>; 1] = [other];
        let after = migrated_debt_held(&last, keys, 7);
        let before = migrated_debt_held(&first, keys, 7);
        let open = migrated_debt_held(&foreign, keys, 7);
        assert(last@[1] == own && first@[0] == own && foreign@[0] == other);
        assert(after && before && !open); // checks migrated_debt_held_rule with retirement_prefetch_client::every_row_is_searched_for_a_migrated_debt in retirement_prefetch::every_row_is_searched_for_a_migrated_debt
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

    pub fn the_first_audit_of_the_incarnation_is_taken() {
        proof {
            reveal_strlit("i1");
            reveal_strlit("i2");
            assert("i1"@[1] != "i2"@[1]);
        }
        let rows: [Option<&str>; 4] = [None, Some("i2"), Some("i1"), Some("i1")];
        let foreign: [Option<&str>; 2] = [None, Some("i2")];
        let first = prefetched_audit_position(&rows, "i1");
        let missing = prefetched_audit_position(&foreign, "i1");
        assert(rows@[0] is None && rows@[1] == Some("i2") && rows@[2] == Some("i1") && rows@[3] == Some("i1"));
        assert(foreign@[0] is None && foreign@[1] == Some("i2"));
        assert(first == Some(2usize) && missing is None); // checks prefetched_audit_position_rule with retirement_prefetch_client::the_first_audit_of_the_incarnation_is_taken in retirement_prefetch::the_first_audit_of_the_incarnation_is_taken
    }
}

verus! {
    pub fn only_a_part_of_the_expected_type_is_used(value: u64) {
        let used = usable_part(BatchPart::Expected(value));
        let missing = usable_part(BatchPart::<u64>::Missing);
        let other = usable_part(BatchPart::<u64>::Other);
        let ghost exact = used == Some(value) && missing is None && other is None;
        assert(exact); // checks usable_part_rule with retirement_prefetch_client::only_a_part_of_the_expected_type_is_used in retirement_prefetch::a_damaged_batch_is_never_read_as_empty
    }

    pub fn the_first_row_is_taken(first: u64, second: u64)
        requires first != second,
    {
        let empty: Vec<u64> = Vec::new();
        let none = first_row(empty);
        let mut rows = Vec::new();
        rows.push(first);
        rows.push(second);
        let taken = first_row(rows);
        assert(none is None && taken == Some(first)); // checks first_row_rule with retirement_prefetch_client::the_first_row_is_taken in retirement_prefetch::a_damaged_batch_is_never_read_as_empty
    }
}
