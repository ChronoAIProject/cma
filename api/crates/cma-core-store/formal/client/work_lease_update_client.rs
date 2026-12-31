use cma_core_store::work_lease_update::rules::*;
use vstd::prelude::*;

verus! {
    pub fn historical_step_requires_an_unpromoted_work_record() {
        let legacy = Some(WorkFormatFields { authority_protocol: false, historical_step: false });
        let current = Some(WorkFormatFields { authority_protocol: true, historical_step: false });
        let missing = retain_work_step(true, None);
        let workspace = retain_work_step(false, legacy);
        let sandbox = retain_work_step(true, legacy);
        let promoted = retain_work_step(true, current);
        assert(!missing && !workspace && sandbox && !promoted); // checks retain_work_step_rule as work-lease-update-historical with work_lease_update_client::historical_step_requires_an_unpromoted_work_record in work_lease_update::replacement_and_acquisition_keep_lease_and_schema_contracts
    }

    pub fn only_renewed_v1_uses_short_acquisition() {
        let short = acquisition_is_short(Some("renewed_v1"));
        let future = acquisition_is_short(Some("renewed_v2"));
        let absent = acquisition_is_short(None);
        assert(short && !future && !absent); // checks acquisition_short_rule as work-lease-update-short with work_lease_update_client::only_renewed_v1_uses_short_acquisition in work_lease_update::replacement_and_acquisition_keep_lease_and_schema_contracts
    }

    pub fn the_same_claim_keeps_its_stored_expiry(stored: Ghost<ClaimSide>) {
        let plan = expiry_source();
        let ghost next = ClaimSide { expiry: stored@.expiry + 9, ..stored@ };
        assert(replaced_expiry(plan, stored@, next) == stored@.expiry && replaced_expiry(plan, stored@, ClaimSide { fence: stored@.fence + 1, ..next }) == next.expiry && replaced_expiry(plan, stored@, ClaimSide { holder: stored@.holder + 1, ..next }) == next.expiry); // checks expiry_source_rule as work-lease-update-expiry with work_lease_update_client::the_same_claim_keeps_its_stored_expiry in work_lease_update::a_replacement_keeps_its_exact_lease_expressions
    }

    pub fn a_promoted_row_is_not_demoted() {
        let plan = promotion_plan(5, 6, 7);
        assert(promoted_row(plan, 3, 1, None) == (3int, Some("renewed_v1"@)) && promoted_row(plan, 3, 6, None) == (6int, Some("renewed_v1"@)) && promoted_row(plan, 1, 1, None) == (1int, None::<Seq<char>>)); // checks promotion_rule as work-lease-update-promotion with work_lease_update_client::a_promoted_row_is_not_demoted in work_lease_update::a_replacement_keeps_its_exact_lease_expressions
    }

    pub fn a_short_claim_ends_within_fifteen_seconds() {
        let term = short_term();
        assert(short_deadline(term, 900, 100) == 115 && short_deadline(term, 110, 100) == 110); // checks short_term_rule as work-lease-update-term with work_lease_update_client::a_short_claim_ends_within_fifteen_seconds in work_lease_update::a_replacement_keeps_its_exact_lease_expressions
    }
}
