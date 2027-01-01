use cma_core_store::work_lease_renewal::rules::*;
use vstd::prelude::*;

verus! {
    pub fn expiry_is_scaled_only_when_signed_millis_fit() {
        let zero = renewal_expiry_millis(Some(0));
        let last = renewal_expiry_millis(Some(9_223_372_036_854_775));
        let over = renewal_expiry_millis(Some(9_223_372_036_854_776));
        assert(zero == Some(0i64) && last == Some(9_223_372_036_854_775_000i64) && over is None); // checks renewal_millis_rule as work-lease-renewal-millis with work_lease_renewal_client::expiry_is_scaled_only_when_signed_millis_fit in work_lease_renewal::renewal_policy_and_bson_deadline
        let negative = legacy_remaining_millis(-17);
        let positive = legacy_remaining_millis(8);
        assert(negative == 0 && positive == 8); // checks legacy_remaining_rule as work-lease-renewal-remaining with work_lease_renewal_client::expiry_is_scaled_only_when_signed_millis_fit in work_lease_renewal::renewal_policy_and_bson_deadline
    }

    pub fn request_mode_drives_the_deadline() {
        let short = renewal_deadline(true);
        let legacy = renewal_deadline(false);
        assert(short is Short && legacy is Legacy); // checks renewal_deadline_rule as work-lease-renewal-deadline with work_lease_renewal_client::request_mode_drives_the_deadline in work_lease_renewal::renewal_policy_and_bson_deadline
    }
}
