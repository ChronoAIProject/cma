use cma_core_store::create_rollback::pool_claim_parent::rules::{
    prepare_rollback_documents_one_answer,
    rollback_parent_documents_rule,
};
use cma_core_store::create_rollback::pool_claim_parent::rules::{
    finality_parent_read, prepare_rollback_documents, rollback_parent_preparation,
    rollback_parent_write, unsent_claim_write,
};
use vstd::prelude::*;

verus! {
    pub fn linked_rollback_preparation(context: &u8, guard: &u8) {
        let plan = rollback_parent_preparation(context, guard);
        let example = rollback_parent_preparation(&10u8, &20u8);
        let ghost retained_preparation = plan.context == context
            && plan.guard == guard
            && example.status@ == "provisioning"@
            && example.phase is FencingRollback
            && example.require_live_lease
            && *example.context == 10
            && *example.guard == 20;
        assert(retained_preparation); // checks rollback_parent_preparation_rule with pool_claim_parent_client::linked_rollback_preparation in pool_claim_parent::rollback_preparation_preserves_selector_and_guard
    }

    pub fn linked_rollback_documents(phase: u64, supplied_guard: &u64) {
        let guard = &42u64;
        let phase_refused = prepare_rollback_documents(Err(7u64), guard,
            |value: &u64| -> (encoded: Result<u64, u64>)
                requires false,
                ensures encoded == Ok(*value),
            { Ok(*value) });
        let reject = |_: &u64| -> (encoded: Result<u64, u64>)
            ensures encoded == Err(8u64),
        { Err(8u64) };
        let encode = |value: &u64| -> (encoded: Result<u64, u64>)
            ensures encoded == Ok(*value),
        { Ok(*value) };
        assert(reject.ensures((guard,), Err(8u64)));
        assert(encode.ensures((guard,), Ok(*guard)));
        assert(encode.ensures((supplied_guard,), Ok(*supplied_guard)));
        let guard_refused = prepare_rollback_documents(Ok(9u64), guard, reject);
        let prepared = prepare_rollback_documents(Ok(9u64), guard, encode);
        assert(phase_refused == Err(7) && guard_refused == Err(8) && prepared == Ok((9, 42))); // checks rollback_parent_documents_rule with pool_claim_parent_client::linked_rollback_documents in pool_claim_parent::rollback_preparation_refuses_phase_before_guard_encoding

        let supplied = prepare_rollback_documents(Ok(phase), supplied_guard, encode);
        assert(supplied == Ok((phase, *supplied_guard)));
    }

    pub fn linked_rollback_parent(id: &str, fence: u64, at: i64, phase: &u8, guard: &u8) {
        let plan = rollback_parent_write(id, fence, phase, guard, at);
        let p = rollback_parent_write("sbx", 8, &1u8, &2u8, 12);
        let ghost retained_parent = (plan.sandbox_id@, plan.fence, plan.timestamp) == (id@, fence, at)
            && plan.applicable.phase == phase
            && plan.applicable.missing_or_exact.exact == guard
            && p.status@ == "provisioning"@
            && p.applicable.absent_authority@ == "warm_pool_v2_detached_authority"@
            && p.applicable.missing_or_exact.path@ == "$warm_pool_v2_claim_guard"@
            && p.applicable.missing_or_exact.absent_type@ == "missing"@
            && *p.applicable.phase == 1
            && *p.applicable.missing_or_exact.exact == 2
            && p.timestamp_field@ == "warm_pool_v2_claim_guard_fenced_at_ms"@
            && p.timestamp == 12;
        assert(retained_parent); // checks rollback_parent_write_rule with pool_claim_parent_client::linked_rollback_parent in pool_claim_parent::rollback_parent_requires_matching_guard_or_missing
    }

    pub fn linked_unsent_parent(id: &str, at: i64) {
        let plan = unsent_claim_write(id, at);
        let p = unsent_claim_write("sbx", -1);
        let ghost retained_unsent = plan.sandbox_id@ == id@
            && plan.timestamp == at
            && p.id_field@ == "_id"@
            && p.absent_post_and_inactive.absent_post@ == "op_create_provider_posts.claim"@
            && p.absent_post_and_inactive.status_field@ == "status"@
            && p.absent_post_and_inactive.live_status@ == "provisioning"@
            && p.absent_post_and_inactive.phase_field@ == "op_lease.phase"@
            && p.absent_post_and_inactive.live_phase@ == "executing"@
            && p.timestamp_field@ == "warm_pool_v2_claim_unsent_settled_at_ms"@
            && p.timestamp == -1;
        assert(retained_unsent); // checks unsent_claim_write_rule with pool_claim_parent_client::linked_unsent_parent in pool_claim_parent::unsent_parent_requires_absent_post_and_nonexecuting_phase
    }

    pub fn linked_finality_parent(id: &str) {
        let plan = finality_parent_read(id);
        let ghost exact_read = plan.id_field@ == "_id"@ && plan.sandbox_id@ == id@ && plan.include == 1
            && plan.fields@[0]@ == "status"@ && plan.fields@[1]@ == "op_lease"@
            && plan.fields@[2]@ == "op_create_allocation_dispatch"@
            && plan.fields@[3]@ == "op_create_provider_posts.claim"@
            && plan.fields@[4]@ == "warm_pool_v2_claim_guard"@;
        assert(exact_read); // checks finality_parent_read_rule with pool_claim_parent_client::linked_finality_parent in pool_claim_parent::the_finality_read_asks_for_its_own_sandbox_and_five_facts
    }

proof fn prepare_rollback_documents_has_unique_result<G, E, D, F: FnOnce(&G) -> Result<D, E>>(
    phase: Result<D, E>,
    guard: &G,
    encode_guard: F,
    one: Result<(D, D), E>,
    other: Result<(D, D), E>,
)
    requires
        prepare_rollback_documents_one_answer(phase, guard, encode_guard),
        rollback_parent_documents_rule(phase, guard, encode_guard, one),
        rollback_parent_documents_rule(phase, guard, encode_guard, other),
    ensures
        one == other,
{
}

}
