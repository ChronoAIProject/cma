use cma_usage::billing_store_rules::*;
use vstd::prelude::*;

verus! {

pub fn the_write_requires_one_actual_mongo_match() {
    let missed = billing_claim_write(0);
    let one = billing_claim_write(1);
    let multiple = billing_claim_write(2);
    assert(!missed && one && !multiple); // checks billing_claim_write_rule as billing_claim_write with billing_store_client::the_write_requires_one_actual_mongo_match in billing_storage_boundary::billing_storage_keeps_the_single_write_and_uncertain_outcome
}

pub fn only_a_confirmed_delivery_clears_an_uncertain_outcome() {
    proof { reveal_strlit("provider_outcome_unknown"); reveal_strlit("provider_rejected_events"); }
    let success = billing_finish(None);
    let failed = billing_finish(Some("provider_rejected_events"));
    assert(success.delivered && !failed.delivered && success.error is Clear // checks billing_finish_rule as billing_finish with billing_store_client::only_a_confirmed_delivery_clears_an_uncertain_outcome in billing_storage_boundary::billing_storage_keeps_the_single_write_and_uncertain_outcome
        && (failed.error matches FinishError::RetainOrRecord { uncertain, received }
            && uncertain@ == "provider_outcome_unknown"@ && received@ == "provider_rejected_events"@));
}

pub fn only_beginning_a_post_sets_the_uncertain_marker() {
    let renewing = billing_begin(false);
    let sending = billing_begin(true);
    assert(renewing is None && (sending matches Some(marker) && marker@ == "provider_outcome_unknown"@)); // checks billing_begin_rule as billing_begin with billing_store_client::only_beginning_a_post_sets_the_uncertain_marker in billing_storage_boundary::billing_storage_keeps_the_single_write_and_uncertain_outcome
}

}
