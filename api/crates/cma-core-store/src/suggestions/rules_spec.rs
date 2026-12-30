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

    pub open spec fn suggestion_signed_rule(value: u64, signed: i64) -> bool {
        if value <= i64::MAX as u64 {
            signed as int == value as int
        } else {
            signed as int == value as int - 18_446_744_073_709_551_616int
        }
    }

    pub open spec fn suggestion_document_coordinates_rule(
        answer: u64, created_at_ms: u64, deadline_ms: Option<u64>, plan: SuggestionDocumentCoordinates,
    ) -> bool {
        &&& suggestion_signed_rule(answer, plan.answer)
        &&& suggestion_signed_rule(created_at_ms, plan.created_at_ms)
        &&& match deadline_ms {
            None => plan.deadline_ms.is_none(),
            Some(deadline) => plan.deadline_ms.is_some() && suggestion_signed_rule(deadline, plan.deadline_ms.unwrap()),
        }
    }
}
