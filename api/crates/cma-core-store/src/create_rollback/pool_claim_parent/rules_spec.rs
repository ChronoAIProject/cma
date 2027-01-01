verus! {
    pub open spec fn rollback_parent_preparation_rule<C, G>(
        context: &C, guard: &G, plan: &RollbackParentPreparation<'_, C, G>,
    ) -> bool {
        &&& (plan.context, plan.guard) == (context, guard)
        &&& plan.status@ == "provisioning"@
        &&& plan.phase is FencingRollback
        &&& plan.require_live_lease
    }

    #[verifier::prophetic]
    pub open spec fn rollback_parent_documents_rule<G, E, D, F: FnOnce(&G) -> Result<D, E>>(
        phase: Result<D, E>, guard: &G, encode_guard: F, result: Result<(D, D), E>,
    ) -> bool {
        match phase {
            Err(error) => result == Err(error),
            Ok(phase) => match result {
                Ok((prepared, encoded)) => prepared == phase && encode_guard.ensures((guard,), Ok(encoded)),
                Err(error) => encode_guard.ensures((guard,), Err(error)),
            },
        }
    }

    pub open spec fn rollback_parent_write_rule<D>(
        sandbox_id: &str, fence: u64, phase: &D, guard: &D, at_ms: i64,
        plan: &RollbackParentWrite<'_, D>,
    ) -> bool {
        &&& (plan.sandbox_id@, plan.fence, plan.timestamp) == (sandbox_id@, fence, at_ms)
        &&& plan.status@ == "provisioning"@
        &&& (plan.applicable.phase, plan.applicable.missing_or_exact.exact) == (phase, guard)
        &&& (plan.applicable.absent_authority@, plan.applicable.missing_or_exact.path@,
             plan.applicable.missing_or_exact.absent_type@)
            == ("warm_pool_v2_detached_authority"@, "$warm_pool_v2_claim_guard"@, "missing"@)
        &&& plan.timestamp_field@ == "warm_pool_v2_claim_guard_fenced_at_ms"@
    }

    pub open spec fn unsent_claim_write_rule(
        sandbox_id: &str, at_ms: i64, plan: &UnsentClaimWrite<'_>,
    ) -> bool {
        let eligibility = &plan.absent_post_and_inactive;
        &&& (plan.id_field@, plan.sandbox_id@, plan.timestamp) == ("_id"@, sandbox_id@, at_ms)
        &&& (eligibility.absent_post@, eligibility.status_field@, eligibility.live_status@)
            == ("op_create_provider_posts.claim"@, "status"@, "provisioning"@)
        &&& (eligibility.phase_field@, eligibility.live_phase@) == ("op_lease.phase"@, "executing"@)
        &&& plan.timestamp_field@ == "warm_pool_v2_claim_unsent_settled_at_ms"@
    }

    pub open spec fn finality_parent_read_rule(sandbox_id: &str, plan: &FinalityParentRead<'_>) -> bool {
        &&& plan.id_field@ == "_id"@ && plan.sandbox_id@ == sandbox_id@
        &&& plan.include == 1
        &&& plan.fields@[0]@ == "status"@ && plan.fields@[1]@ == "op_lease"@
        &&& plan.fields@[2]@ == "op_create_allocation_dispatch"@
        &&& plan.fields@[3]@ == "op_create_provider_posts.claim"@
        &&& plan.fields@[4]@ == "warm_pool_v2_claim_guard"@
    }

    #[verifier::prophetic]
    pub open spec fn prepare_rollback_documents_one_answer<G, E, D, F: FnOnce(&G) -> Result<D, E>>(
        phase: Result<D, E>, guard: &G, encode_guard: F,
    ) -> bool {
        (phase.is_ok()) ==> {
            &&& encode_guard.requires((guard,))
            &&& exists |answer: Result<D, E>| #[trigger] encode_guard.ensures((guard,), answer)
            &&& forall |one: Result<D, E>, other: Result<D, E>|
                #[trigger] encode_guard.ensures((guard,), one) && #[trigger] encode_guard.ensures((guard,), other)
                    ==> one == other
        }
    }
}
