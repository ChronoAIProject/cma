use cma_core_store::lifecycle_transaction::readback_rules::{
    recorded_effect_confirmed, segmented_change,
};
use vstd::prelude::*;

verus! {
    pub fn only_an_equal_row_confirms_an_effect() {
        let equal = recorded_effect_confirmed(Some(true));
        let changed = recorded_effect_confirmed(Some(false));
        let missing = recorded_effect_confirmed(None);
        assert(equal && !changed && !missing); // checks recorded_effect_confirmed_rule with lifecycle_readback_client::only_an_equal_row_confirms_an_effect in lifecycle_readback::only_an_equal_row_confirms_an_effect
    }

    pub fn only_a_stored_segmented_agent_publishes() {
        let missing = segmented_change(None);
        let complete = segmented_change(Some(false));
        let segmented = segmented_change(Some(true));
        assert(missing is Missing && complete is Complete && segmented is Publish); // checks segmented_change_rule with lifecycle_readback_client::only_a_stored_segmented_agent_publishes in lifecycle_readback::only_a_stored_segmented_agent_publishes
    }
}
