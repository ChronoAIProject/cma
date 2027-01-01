use cma_conversation_service::observation_renewal_rules::observation_renewal;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn renewal_samples_only_live_leases_and_requires_two_strict_deadlines() {
    let missing = observation_renewal(None, None);
    let retained_equal = observation_renewal(Some(Ordering::Equal), Some(Ordering::Less));
    let unsampled = observation_renewal(Some(Ordering::Less), None);
    let proposed_equal = observation_renewal(Some(Ordering::Less), Some(Ordering::Equal));
    let expired = observation_renewal(Some(Ordering::Less), Some(Ordering::Greater));
    let valid = observation_renewal(Some(Ordering::Less), Some(Ordering::Less));
    assert(missing is Revoke && retained_equal is Revoke && unsampled is ObserveProposed && proposed_equal is Revoke && expired is Revoke && valid is Renew); // checks observation_renewal_rule with observation_renewal_rules_client::renewal_samples_only_live_leases_and_requires_two_strict_deadlines in observation_renewal_rules::renewal_samples_only_live_leases_and_requires_two_strict_deadlines
}
}
