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

    pub open spec fn claimable_rule(strategy: &str, now_ms: u64, due: Claimable<'_>) -> bool {
        &&& due.strategy@ == strategy@
        &&& due.waiting@ == "pending"@
        &&& due.held@ == "running"@
        &&& suggestion_signed_rule(now_ms, due.ended_by)
    }

    pub open spec fn claim_owners_rule(selection: Option<usize>, owners: ClaimOwners) -> bool {
        &&& owners is Everyone <==> selection is None
        &&& owners is Nobody <==> selection == Some(0usize)
    }

    pub open spec fn claim_selection_rule<T>(selected: Option<T>, found: T, row: T) -> bool {
        row == (if selected is Some { selected->0 } else { found })
    }

    pub open spec fn suggestion_next_rule<T, D, E>(end: SuggestionEnd<T, D, E>, next: SuggestionNext<T, D, E>) -> bool {
        match end {
            SuggestionEnd::Kept { unaborted: None } => next == SuggestionNext::<T, D, E>::Answer(None),
            SuggestionEnd::Kept { unaborted: Some(error) } => next == SuggestionNext::<T, D, E>::Unavailable(error),
            SuggestionEnd::Refused(refusal) => next == SuggestionNext::<T, D, E>::Refuse(refusal),
            SuggestionEnd::Driver { transient: true, .. } => next is Again,
            SuggestionEnd::Driver { transient: false, error } => next == SuggestionNext::<T, D, E>::Unavailable(error),
            SuggestionEnd::Sent(stored, CommitResolution::Committed) => next == SuggestionNext::<T, D, E>::Answer(Some(stored)),
            SuggestionEnd::Sent(_, CommitResolution::Retry(_)) => next is Again,
            SuggestionEnd::Sent(_, CommitResolution::Unknown(error)) => next == SuggestionNext::<T, D, E>::Unavailable(error),
            SuggestionEnd::Sent(_, CommitResolution::Failed(error)) => next == SuggestionNext::<T, D, E>::Unavailable(error),
        }
    }

    pub open spec fn suggestion_still_claimed_rule(running: bool, same: bool, claimed: bool) -> bool {
        claimed == (running && same)
    }

    pub open spec fn suggestion_agent_fence_rule(
        revision: u64, generation: Option<u64>, fence: Result<(i64, u64), ParentFenceRefusal>,
    ) -> bool {
        &&& revision > i64::MAX ==> fence == Err::<(i64, u64), _>(ParentFenceRefusal::InvalidRevision)
        &&& revision <= i64::MAX && generation is None ==> fence == Err::<(i64, u64), _>(ParentFenceRefusal::MissingGeneration)
        &&& revision <= i64::MAX && generation is Some ==> fence == Ok::<_, ParentFenceRefusal>((revision as i64, generation->0))
    }

    pub open spec fn suggestion_has_result_rule(ready: bool, set: bool, result: bool) -> bool {
        result == (ready && set)
    }
}
