use layer3_adapter::agent_sandbox::home_origin_rules::{
    native_home_allocation_matches, ExpectedNativeHome, RetainedNativeHome,
};
use vstd::prelude::*;

verus! {

pub fn check_native_home_allocation() {
    proof {
        reveal_strlit("legacy");
        reveal_strlit("v2");
        reveal_strlit("foreign");
        reveal_strlit("7");
        reveal_strlit("");
        reveal_strlit("policy");
        reveal_strlit("pool");
        reveal_strlit("template");
    }
    let expected = ExpectedNativeHome {
        policy_digest: "policy",
        legacy_claim_name: "legacy",
        v2_claim_name: "v2",
        pool_name: "pool",
        template_name: "template",
    };
    let original = RetainedNativeHome {
        same_home: true,
        policy_digest: "policy",
        claim_name: "legacy",
        resource_version: "7",
        valid_uids: true,
        pool_name: "pool",
        template_name: "template",
    };
    let legacy = native_home_allocation_matches(&original, &expected);
    let v2 = native_home_allocation_matches(&RetainedNativeHome { claim_name: "v2", ..original }, &expected);
    let foreign_claim = native_home_allocation_matches(&RetainedNativeHome { claim_name: "foreign", ..original }, &expected);
    let wrong_home = native_home_allocation_matches(&RetainedNativeHome { same_home: false, ..original }, &expected);
    let wrong_policy = native_home_allocation_matches(&RetainedNativeHome { policy_digest: "foreign", ..original }, &expected);
    let missing_revision = native_home_allocation_matches(&RetainedNativeHome { resource_version: "", ..original }, &expected);
    let wrong_uids = native_home_allocation_matches(&RetainedNativeHome { valid_uids: false, ..original }, &expected);
    let wrong_pool = native_home_allocation_matches(&RetainedNativeHome { pool_name: "foreign", ..original }, &expected);
    let wrong_template = native_home_allocation_matches(&RetainedNativeHome { template_name: "foreign", ..original }, &expected);
    assert(legacy && v2 && !foreign_claim && !wrong_home && !wrong_policy && !missing_revision && !wrong_uids && !wrong_pool && !wrong_template); // checks native_home_allocation_rule with check_native_home_allocation in native_home_origin::native_home_requires_its_exact_retained_allocation
}

pub proof fn allocation_has_one_answer(
    retained: &RetainedNativeHome<'_>,
    expected: &ExpectedNativeHome<'_>,
    first: bool,
    second: bool,
)
    requires
        layer3_adapter::agent_sandbox::home_origin_rules::native_home_allocation_rule(retained, expected, first),
        layer3_adapter::agent_sandbox::home_origin_rules::native_home_allocation_rule(retained, expected, second),
    ensures first == second,
{
}

}
