verus! {

pub open spec fn pool_policy_schema_rule<Network, Group>(
    network: Option<Network>,
    group: Option<Group>,
    result: PoolPolicySchema<Network, Group>,
) -> bool {
    match result {
        PoolPolicySchema::V1 => !group.is_some() && !network.is_some(),
        PoolPolicySchema::V2(policy) => group.is_none() && network == Some(policy),
        PoolPolicySchema::V3(policy, fs) => network == policy && group == Some(fs),
    }
}

}
