use cma_core_store::work_schema::historical_step_rules::{
    has_historical_sandbox_lifecycle, historical_step_is_valid, historical_unit_tags,
};
use vstd::prelude::*;

verus! {
    pub fn check_historical_shape(index: i64) {
        let workspace = historical_step_is_valid("create_profile_workspace", 2, Some(index));
        assert(workspace == (0 <= index <= 65535));
        assert(historical_unit_tags()[4]@ == "activate"@);
        assert(exists |found: int| 0 <= found < historical_unit_tags().len()
            && #[trigger] historical_unit_tags()[found]@ == "activate"@);
        let allowed = historical_step_is_valid("activate", 1, None);
        let extra = historical_step_is_valid("activate", 2, None);
        let low = historical_step_is_valid("create_profile_workspace", 2, Some(0));
        let high = historical_step_is_valid("create_profile_workspace", 2, Some(65535));
        let overflow = historical_step_is_valid("create_profile_workspace", 2, Some(65536));
        let missing = historical_step_is_valid("create_profile_workspace", 2, None);
        assert(!extra && low && high && !overflow && !missing);
        assert(allowed); // checks historical_step_shape as legacy-work-step-shape with legacy_work_step_client::check_historical_shape in legacy_work_step::historical_work_step_strips_only_the_original_shapes
    }

    pub fn lifecycle_gate() {
        let present = has_historical_sandbox_lifecycle(Some(&1u8));
        let missing = has_historical_sandbox_lifecycle::<u8>(None);
        assert(present && !missing); // checks historical_lifecycle_rule as legacy-work-step-lifecycle with legacy_work_step_client::lifecycle_gate in legacy_work_step::historical_work_step_strips_only_the_original_shapes
    }
}
