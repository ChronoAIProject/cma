use cma_sandbox_contract::capacity_recovery::channel_identity_matches;
use vstd::prelude::*;

verus! {

pub fn check_recovery_channel_id(observed: Option<&str>, expected: &str) {
    let bound = channel_identity_matches(observed, expected);
    match observed {
        Some(id) => assert(bound == (id@ == expected@)), // checks recovery_channel_id with capacity_recovery_client::check_recovery_channel_id in boundary::capabilities::capacity_recovery_binds_the_exact_observed_channel
        None => assert(!bound),
    }
    let missing = channel_identity_matches(None, "concise");
    let different = channel_identity_matches(Some("other"), "same");
    let exact = channel_identity_matches(Some("same"), "same");
    assert(!missing && !different && exact);
}

}
