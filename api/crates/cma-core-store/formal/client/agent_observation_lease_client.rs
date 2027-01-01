use cma_core_store::agent_observation_lease::rules::*;
use vstd::prelude::*;

verus! {
    fn original_version_only() {
        let good = supported_version(1);
        let old = supported_version(0);
        let future = supported_version(2);
        assert(good && !old && !future); // checks observation_lease_version_rule with agent_observation_lease_client::original_version_only in agent_observation_lease::only_version_one_is_supported
    }

    fn identity_bounds_and_zero_epoch() {
        let neutral = lease_identity_shape(0, 0, 0, 1, 256);
        let invalid_epoch = lease_identity_shape(0, 0, 1, 1, 1);
        let empty_agent = lease_identity_shape(1, 1, 0, 0, 1);
        let large_instance = lease_identity_shape(1, 1, 0, 1, 257);
        let maximum = lease_identity_shape(1, 1, 0, 256, 256);
        assert(neutral && !invalid_epoch && !empty_agent && !large_instance && maximum); // checks observation_lease_identity_rule with agent_observation_lease_client::identity_bounds_and_zero_epoch in agent_observation_lease::identity_bounds_match_original_record
    }

    fn refresh_equal_or_earlier() {
        let equal = refresh_within_expiry(5, 5);
        let earlier = refresh_within_expiry(-1, 0);
        let later = refresh_within_expiry(1, 0);
        assert(equal && earlier && !later); // checks observation_lease_refresh_rule with agent_observation_lease_client::refresh_equal_or_earlier in agent_observation_lease::refresh_cannot_follow_expiry
    }

    fn a_lease_needs_its_identity_its_time_and_its_refresh() {
        let all = lease_accepted(1, 10, 9, 5, 8, true);
        let identity = lease_accepted(1, 10, 9, 0, 8, true);
        let undated = lease_accepted(1, 10, 9, 5, 8, false);
        let late = lease_accepted(1, 10, 11, 5, 8, true);
        assert(all && !identity && !undated && !late); // checks observation_lease_accepted_rule with agent_observation_lease_client::a_lease_needs_its_identity_its_time_and_its_refresh in agent_observation_lease::refresh_cannot_follow_expiry
    }

}
