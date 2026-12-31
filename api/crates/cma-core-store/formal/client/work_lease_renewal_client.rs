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

    pub fn only_short_rows_are_capped_and_no_expiry_moves_back() {
        proof { reveal_strlit("renewed_v1"); reveal_strlit("legacy"); }
        let short = deadline_plan(true, 15);
        let legacy = deadline_plan(false, 15);
        let ghost renewed = Some("renewed_v1"@);
        assert("renewed_v1"@.len() != "legacy"@.len());
        assert(planned_deadline(short, None, None, 900, 100) == 115 && planned_deadline(short, None, None, 110, 100) == 110 && planned_deadline(short, None, Some(300int), 900, 100) == 300 && planned_deadline(legacy, renewed, Some(90int), 900, 100) == 115 && planned_deadline(legacy, None, Some(90int), 900, 100) == 900 && planned_deadline(legacy, Some("legacy"@), None, 900, 100) == 900 && planned_deadline(legacy, None, Some(950int), 900, 100) == 950); // checks deadline_plan_rule as work-lease-renewal-plan with work_lease_renewal_client::only_short_rows_are_capped_and_no_expiry_moves_back in work_lease_renewal::renewal_policy_and_bson_deadline
    }
}
