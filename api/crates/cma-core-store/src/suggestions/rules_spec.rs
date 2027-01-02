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

    pub open spec fn suggestion_parent_fence_rule<D>(
        sandbox: &str,
        owner: &str,
        revision: u64,
        generation: Option<u64>,
        versions: D,
        result: Result<ParentFencePlan<D>, ParentFenceRefusal>,
    ) -> bool {
        let representable = revision as int <= i64::MAX as int;
        match result {
            Err(ParentFenceRefusal::InvalidRevision) => !representable,
            Err(ParentFenceRefusal::MissingGeneration) => representable && generation.is_none(),
            Ok(plan) => {
                &&& representable && generation == Some(plan.generation)
                &&& plan.sandbox@ == sandbox@
                &&& plan.predicate@ =~= seq![
                    ("record.id", ParentFencePredicate::Text(sandbox)),
                    ("document_schema_version", ParentFencePredicate::Schema(versions)),
                    ("owner", ParentFencePredicate::Text(owner)),
                    ("record.owner", ParentFencePredicate::Text(owner)),
                    ("status", ParentFencePredicate::Text("active")),
                    ("record.status", ParentFencePredicate::Text("active")),
                    ("revision", ParentFencePredicate::Revision(revision as i64)),
                    ("record.revision", ParentFencePredicate::Revision(revision as i64)),
                    ("ledger_maintenance", ParentFencePredicate::Exists(false)),
                    ("channel_reuse_cleanup_execution", ParentFencePredicate::Exists(false)),
                ]
                &&& plan.increment_field@ == "suggestion_completion_fence"@
                &&& plan.increment == 1
            },
        }
    }

    pub open spec fn suggestion_identity_rule(
        stored: SuggestionIdentity<'_>, requested: SuggestionIdentity<'_>, matched: bool,
    ) -> bool {
        let same_scope = stored.scope.turn == requested.scope.turn && stored.scope.answer == requested.scope.answer;
        let same_row = stored.owner@ == requested.owner@ && stored.agent@ == requested.agent@ && stored.strategy@ == requested.strategy@;
        matched <==> same_scope && same_row
    }
}
