use cma_core_store::work_claim_authority::rules::*;
use vstd::prelude::*;

verus! {
    pub fn live_work_fence_must_fit_signed_bson_and_have_a_holder() {
        let last = held_work_fence("member", 9_223_372_036_854_775_807u64);
        let over = held_work_fence("member", 9_223_372_036_854_775_808u64);
        let zero = held_work_fence("member", 0);
        let empty = held_work_fence("", 1);
        proof { reveal_strlit("member"); reveal_strlit(""); }
        assert("member"@.len() == 6);
        assert(""@.len() == 0);
        assert(last == Some(9_223_372_036_854_775_807i64) && over is None && zero is None && empty is None); // checks held_work_fence_rule as work-claim-authority-held with work_claim_authority_client::live_work_fence_must_fit_signed_bson_and_have_a_holder in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }

    pub fn deadline_clause_is_absent_or_uses_the_exact_value() {
        let absent = acquisition_deadline(None);
        let present = acquisition_deadline(Some(20_000));
        assert(absent is Due && (present matches AcquisitionDeadline::Future(value) && value == 20_000)); // checks acquisition_deadline_rule as work-claim-authority-deadline with work_claim_authority_client::deadline_clause_is_absent_or_uses_the_exact_value in work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
    }
}
