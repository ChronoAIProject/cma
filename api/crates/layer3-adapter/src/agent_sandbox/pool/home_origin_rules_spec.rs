verus! {

pub open spec fn native_home_allocation_rule(
    retained: &RetainedNativeHome<'_>,
    expected: &ExpectedNativeHome<'_>,
    matches: bool,
) -> bool {
    matches == {
        &&& retained.same_home
        &&& retained.policy_digest@ == expected.policy_digest@
        &&& (retained.claim_name@ == expected.legacy_claim_name@
            || retained.claim_name@ == expected.v2_claim_name@)
        &&& retained.resource_version@.len() > 0
        &&& retained.valid_uids
        &&& retained.pool_name@ == expected.pool_name@
        &&& retained.template_name@ == expected.template_name@
    }
}

}
