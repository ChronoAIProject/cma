use cma_sandbox_domain::lease::{current_lease_expiry, lease_facts, ActiveOpLease};
use vstd::prelude::*;

verus! {

pub fn check_current_lease_expiry(lease: ActiveOpLease, expiry: i64) {
    let ghost prior = lease_facts(&lease);
    let result = current_lease_expiry(lease, expiry);
    assert(lease_facts(&result) == (prior.0, prior.1, prior.2, prior.3, prior.4, expiry, prior.6, prior.7)); // checks current_lease_expiry_result with current_lease_expiry_client::check_current_lease_expiry in current_lease_expiry::current_lease_expiry_preserves_exact_admission
}

}
