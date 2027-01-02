use cma_core_store::suggestions::rules::*;
use vstd::prelude::*;

verus! {
    fn lookup(owner: &str, agent: &str, requested: SuggestionScope, strategy: &str) {
        let fixed = suggestion_lookup("tenant", "agt_one", SuggestionScope { turn: 3, answer: 7 }, "contextual-v3");
        assert(fixed.answer == 7); // checks suggestion_lookup_rule with suggestions_client::lookup in suggestions::lookup_uses_the_requested_owner_agent_answer_and_strategy
        assert(fixed.owner@ == "tenant"@ && fixed.agent@ == "agt_one"@ && fixed.strategy@ == "contextual-v3"@);
        assert(fixed.owner_field@ == "owner"@ && fixed.agent_field@ == "agent_id"@);
        assert(fixed.answer_field@ == "answer_sequence"@ && fixed.strategy_field@ == "version"@);
        let wrapped = suggestion_lookup("tenant", "agt_one", SuggestionScope { turn: 3, answer: u64::MAX }, "contextual-v3");
        assert(wrapped.answer == -1);
        let actual = suggestion_lookup(owner, agent, requested, strategy);
        assert(actual.owner@ == owner@ && actual.agent@ == agent@ && actual.strategy@ == strategy@);
        if requested.answer <= i64::MAX as u64 {
            assert(actual.answer as int == requested.answer as int);
        }
    }

    fn scope(stored: SuggestionScope, requested: SuggestionScope) {
        let wanted = SuggestionScope { turn: 3, answer: 7 };
        let other_turn = suggestion_scope_matches(SuggestionScope { turn: 4, answer: 7 }, wanted);
        assert(!other_turn); // checks suggestion_scope_rule with suggestions_client::scope in suggestions::scope_requires_both_turn_and_answer
        let other_answer = suggestion_scope_matches(SuggestionScope { turn: 3, answer: 8 }, wanted);
        assert(!other_answer);
        let exact = suggestion_scope_matches(wanted, wanted);
        assert(exact);
        let matched = suggestion_scope_matches(stored, requested);
        assert(matched == (stored.turn == requested.turn && stored.answer == requested.answer));
    }

    fn signed(value: u64) {
        let wrapped = suggestion_signed(i64::MAX as u64 + 1);
        assert(wrapped == i64::MIN); // checks suggestion_signed_rule with suggestions_client::signed in suggestions::signed_coordinates_keep_the_existing_signed_bit_pattern
        let largest = suggestion_signed(i64::MAX as u64);
        assert(largest == i64::MAX);
        let all_bits = suggestion_signed(u64::MAX);
        assert(all_bits == -1);
        let actual = suggestion_signed(value);
        assert(value <= i64::MAX as u64 ==> actual as int == value as int);
        assert(value > i64::MAX as u64 ==> actual as int == value as int - 18_446_744_073_709_551_616int);
    }

    fn document_coordinates(answer: u64, created_at: u64, deadline: Option<u64>) {
        let recorded = suggestion_document_coordinates(7, 1000, Some(1070u64));
        assert(recorded.created_at_ms == 1000); // checks suggestion_document_coordinates_rule with suggestions_client::document_coordinates in suggestions::stored_document_keeps_answer_creation_and_deadline_distinct
        assert(recorded.answer == 7 && recorded.deadline_ms == Some(1070i64));
        let no_deadline = suggestion_document_coordinates(7, u64::MAX, None);
        assert(no_deadline.created_at_ms == -1 && no_deadline.deadline_ms.is_none());
        let actual = suggestion_document_coordinates(answer, created_at, deadline);
        assert(answer <= i64::MAX as u64 ==> actual.answer as int == answer as int);
        assert(created_at <= i64::MAX as u64 ==> actual.created_at_ms as int == created_at as int);
        assert(actual.deadline_ms.is_none() == deadline.is_none());
    }

    fn parent_fence(sandbox: &str, owner: &str, revision: u64, generation: Option<u64>, versions: u64) {
        let fixed = suggestion_parent_fence("sbx_one", "tenant", 9, Some(5u64), 17u64);
        let Ok(fixed) = fixed else {
            assert(false);
            return;
        };
        assert(fixed.increment == 1); // checks suggestion_parent_fence_rule with suggestions_client::parent_fence in suggestions::parent_fence_preserves_the_ordered_guard_and_update
        assert(fixed.increment_field@ == "suggestion_completion_fence"@);
        assert(fixed.sandbox@ == "sbx_one"@ && fixed.generation == 5);
        assert(fixed.predicate[0] == ("record.id", ParentFencePredicate::Text("sbx_one")));
        assert(fixed.predicate[1] == ("document_schema_version", ParentFencePredicate::Schema(17u64)));
        assert(fixed.predicate[2] == ("owner", ParentFencePredicate::Text("tenant")));
        assert(fixed.predicate[3] == ("record.owner", ParentFencePredicate::Text("tenant")));
        assert(fixed.predicate[4] == ("status", ParentFencePredicate::Text("active")));
        assert(fixed.predicate[5] == ("record.status", ParentFencePredicate::Text("active")));
        assert(fixed.predicate[6] == ("revision", ParentFencePredicate::Revision(9)));
        assert(fixed.predicate[7] == ("record.revision", ParentFencePredicate::Revision(9)));
        assert(fixed.predicate[8] == ("ledger_maintenance", ParentFencePredicate::Exists(false)));
        assert(fixed.predicate[9] == ("channel_reuse_cleanup_execution", ParentFencePredicate::Exists(false)));

        let overflow = suggestion_parent_fence("sbx_one", "tenant", i64::MAX as u64 + 1, None, 17u64);
        assert(matches!(overflow, Err(ParentFenceRefusal::InvalidRevision)));
        let missing = suggestion_parent_fence("sbx_one", "tenant", i64::MAX as u64, None, 17u64);
        assert(matches!(missing, Err(ParentFenceRefusal::MissingGeneration)));

        match suggestion_parent_fence(sandbox, owner, revision, generation, versions) {
            Err(ParentFenceRefusal::InvalidRevision) => assert(revision > i64::MAX as u64),
            Err(ParentFenceRefusal::MissingGeneration) => assert(revision <= i64::MAX as u64 && generation.is_none()),
            Ok(plan) => {
                assert(plan.sandbox@ == sandbox@ && generation == Some(plan.generation));
                assert(revision <= i64::MAX as u64);
                assert(plan.predicate[1].1 == ParentFencePredicate::Schema(versions));
                assert(plan.predicate[2].1 == ParentFencePredicate::Text(owner));
                assert(plan.predicate[6].1 == ParentFencePredicate::Revision(revision as i64));
            },
        }
    }

    fn identity(stored: SuggestionIdentity<'_>, requested: SuggestionIdentity<'_>) {
        let matched = suggestion_identity_matches(stored, requested);
        let ghost exact = stored.owner@ == requested.owner@
            && stored.agent@ == requested.agent@
            && stored.strategy@ == requested.strategy@
            && stored.scope.turn == requested.scope.turn
            && stored.scope.answer == requested.scope.answer;
        assert(matched == exact); // checks suggestion_identity_rule with suggestions_client::identity in suggestions::a_stored_suggestion_answers_only_the_requested_identity
    }
}
