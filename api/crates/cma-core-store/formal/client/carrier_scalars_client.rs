use cma_core_store::agent_capacity_recovery::carrier_scalars::{
    recovery_carrier_long_fits, recovery_carrier_text_fits,
};
use vstd::prelude::*;

verus! {
    fn text_keeps_both_limits() {
        let at_min = recovery_carrier_text_fits(1, 1, 512);
        let at_max = recovery_carrier_text_fits(512, 1, 512);
        assert(at_min && at_max);
        let too_many = recovery_carrier_text_fits(513, 1, 512);
        assert(!too_many);
        let empty = recovery_carrier_text_fits(0, 1, 512);
        assert(!empty); // checks recovery_carrier_text_rule with carrier_scalars_client::text_keeps_both_limits in recovery_carrier_scalars::carrier_text_bounds_count_unicode_scalars
    }

    fn signed_bson_value_must_be_present_and_bounded() {
        let min = recovery_carrier_long_fits(Some(1), 1, 512);
        let max = recovery_carrier_long_fits(Some(512), 1, 512);
        assert(min && max);
        let missing = recovery_carrier_long_fits(None, 1, 512);
        assert(!missing);
        let too_large = recovery_carrier_long_fits(Some(513), 1, 512);
        assert(!too_large); // checks recovery_carrier_long_rule with carrier_scalars_client::signed_bson_value_must_be_present_and_bounded in recovery_carrier_scalars::carrier_long_bounds_keep_signed_bson_values
    }
}
