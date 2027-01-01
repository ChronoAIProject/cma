use cma_sandbox_adapter::discovery_policy::discovery_inventory_optional;
use vstd::prelude::*;

verus! {

pub fn only_successful_inventory_observations_are_included() {
    let included = discovery_inventory_optional::<u8, u8>(Ok(7));
    let refused = discovery_inventory_optional::<u8, u8>(Err(11));
    assert(included == Some(7) && refused.is_none()); // checks discovery_inventory_optional_rule with native_pool_discovery::only_successful_inventory_observations_are_included in reflector_watch::reflector_pool_scope_keeps_the_original_template
}

}
