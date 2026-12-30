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
}
