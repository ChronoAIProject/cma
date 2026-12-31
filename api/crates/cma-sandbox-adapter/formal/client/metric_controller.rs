use cma_sandbox_adapter::{
    metric_controller_policy::{
        controller_identity_matches, controller_route, ControllerIdentity, ControllerRoute,
    },
    NATIVE_POOL_API_VERSION,
};
use vstd::prelude::*;

verus! {

pub fn metric_controller_route_examples() {
    let pool = controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxWarmPool");
    let claim = controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxClaim");
    let wrong = controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxClaimCopy");
    let old = controller_route(1, Some(true), "extensions.agents.x-k8s.io/v1alpha1", "SandboxClaim");
    let absent = controller_route(1, None, NATIVE_POOL_API_VERSION, "SandboxWarmPool");
    let ambiguous = controller_route(2, Some(true), NATIVE_POOL_API_VERSION, "SandboxWarmPool");
    assert(pool is WarmPool && claim is Claim && old is Missing && absent is Missing && ambiguous is Missing);
    assert(wrong is Unsupported); // checks controller_route_rule with metric_controller::metric_controller_route_examples in metric_controller_binds_original_owner_and_identity
}

pub fn metric_controller_identity_examples() {
    let expected = ControllerIdentity {
        member_namespace: Some("native"), parent_namespace: Some("native"),
        uid: Some("uid"), deployment: Some("staging"),
    };
    let wrong = ControllerIdentity { parent_namespace: Some("foreign"), ..expected };
    let exact = controller_identity_matches(expected, expected, true, false, false);
    let foreign = controller_identity_matches(wrong, expected, true, false, false);
    let marked_pool = controller_identity_matches(expected, expected, true, false, true);
    let marked_claim = controller_identity_matches(expected, expected, false, true, true);
    assert(exact && !foreign && !marked_pool && marked_claim); // checks controller_identity_rule with metric_controller::metric_controller_identity_examples in metric_controller_binds_original_owner_and_identity
}

}
