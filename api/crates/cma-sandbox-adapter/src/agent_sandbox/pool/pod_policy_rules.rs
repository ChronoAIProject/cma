//! Select the original native pool policy schema and retain its exact inputs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pod_policy_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PoolPolicySchema<Network, Group> {
    V1,
    V2(Network),
    V3(Option<Network>, Group),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_policy_schema_rule(network, group, result)))]
pub fn pool_policy_schema<Network, Group>(
    network: Option<Network>,
    group: Option<Group>,
) -> PoolPolicySchema<Network, Group> {
    match (network, group) {
        (None, None) => PoolPolicySchema::V1,
        (Some(network), None) => PoolPolicySchema::V2(network),
        (network, Some(group)) => PoolPolicySchema::V3(network, group),
    }
}
