use cma_sandbox_adapter::native_pool_pod_policy_rules::*;
use vstd::prelude::*;

verus! {

pub fn field_presence_selects_the_original_schema_and_payload() {
    let old = pool_policy_schema::<u8, u8>(None, None);
    let network = pool_policy_schema::<u8, u8>(Some(4), None);
    let fs = pool_policy_schema::<u8, u8>(None, Some(6));
    let both = pool_policy_schema::<u8, u8>(Some(4), Some(6));
    let old_matches = matches!(old, PoolPolicySchema::V1);
    let network_matches = matches!(network, PoolPolicySchema::V2(4));
    let fs_matches = matches!(fs, PoolPolicySchema::V3(None, 6));
    let both_match = matches!(both, PoolPolicySchema::V3(Some(4), 6));
    assert(old_matches && network_matches && fs_matches && both_match); // checks pool_policy_schema_rule with pod_policy::field_presence_selects_the_original_schema_and_payload in pod_policy::native_pool_policy_keeps_the_four_serialization_shapes
}

}
