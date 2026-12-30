verus! {
    pub open spec fn suggestion_lookup_rule(
        owner: &str, agent: &str, requested: SuggestionScope,
        strategy: &str, plan: SuggestionLookup,
    ) -> bool {
        plan.owner_field@ == "owner"@ && plan.owner@ == owner@
            && plan.agent_field@ == "agent_id"@ && plan.agent@ == agent@
            && plan.answer_field@ == "answer_sequence"@
            && plan.answer as int == if requested.answer <= i64::MAX as u64 {
                requested.answer as int
            } else {
                requested.answer as int - 18_446_744_073_709_551_616int
            }
            && plan.strategy_field@ == "version"@ && plan.strategy@ == strategy@
    }

    pub open spec fn suggestion_scope_rule(
        stored: SuggestionScope, requested: SuggestionScope, matched: bool,
    ) -> bool {
        matched <==> (stored.turn, stored.answer) == (requested.turn, requested.answer)
    }
}
