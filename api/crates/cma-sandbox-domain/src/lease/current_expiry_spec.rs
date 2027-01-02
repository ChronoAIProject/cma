use super::{lease_facts, lease_with_current_expiry};

verus! {

pub open spec fn current_lease_expiry_result(lease: ActiveOpLease, expiry: i64, result: ActiveOpLease) -> bool {
    let prior = lease_facts(&lease);
    let current = lease_facts(&result);
    &&& result == lease_with_current_expiry(lease, expiry)
    &&& current == (prior.0, prior.1, prior.2, prior.3, prior.4, expiry, prior.6, prior.7)
}

}
