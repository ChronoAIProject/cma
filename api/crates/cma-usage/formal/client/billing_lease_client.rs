use cma_usage::billing_lease_rules::*;
use vstd::prelude::*;

verus! {

pub fn billing_clock_applies_elapsed_seconds_and_both_signed_bounds() {
    let ordinary = billing_lease_clock(100, 3);
    let high = billing_lease_clock(i64::MAX - 1, 2);
    let low = billing_lease_clock(i64::MIN, u64::MAX);
    let converted = billing_lease_clock(100, u64::MAX);
    assert(ordinary == 103 && high == i64::MAX && low == i64::MIN && converted == 99); // checks billing_lease_clock_rule as billing_lease_clock with billing_lease_client::billing_clock_applies_elapsed_seconds_and_both_signed_bounds in billing_lease_boundary::lease_uses_the_exact_signed_clock_and_post_phase
}

pub fn receiving_no_acknowledgement_after_the_post_stays_unknown() {
    proof {
        reveal_strlit("provider_outcome_unknown");
        reveal_strlit("billing_claim_lost");
    }
    let before = billing_claim_loss(false);
    let after = billing_claim_loss(true);
    assert(before@ == "billing_claim_lost"@ && after@ == "provider_outcome_unknown"@); // checks billing_claim_loss_rule as billing_claim_loss with billing_lease_client::receiving_no_acknowledgement_after_the_post_stays_unknown in billing_lease_boundary::lease_uses_the_exact_signed_clock_and_post_phase
}

}
