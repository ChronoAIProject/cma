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
}
