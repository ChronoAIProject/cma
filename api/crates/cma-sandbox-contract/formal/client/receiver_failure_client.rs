use cma_sandbox_contract::receiver_failure::retirement_capture_matches_owner;
use vstd::prelude::*;

verus! {

pub fn check_retirement_capture_matches_owner(
    active: (u32, &str, &str, u64),
    observed: (u32, &str, &str, u64),
) {
    let matched = retirement_capture_matches_owner(active, observed);
    let ghost exact_owner = active.3 == observed.3
        && active.2@ == observed.2@
        && active.1@ == observed.1@
        && active.0 == observed.0;
    assert(matched == exact_owner); // checks retirement_capture_matches_owner_rule with receiver_failure_client::check_retirement_capture_matches_owner in receiver_failure::retirement_refusal_requires_the_exact_live_owner
}

}
