use cma_sandbox_adapter::{
    metric_controller_policy::{
        controller_identity_matches, controller_route, ControllerIdentity, ControllerRoute,
    },
    NATIVE_POOL_API_VERSION,
};

#[test]
fn metric_controller_binds_original_owner_and_identity() {
    assert_eq!(
        controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxWarmPool"),
        ControllerRoute::WarmPool
    );
    assert_eq!(
        controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxClaim"),
        ControllerRoute::Claim
    );
    assert_eq!(
        controller_route(1, Some(true), NATIVE_POOL_API_VERSION, "SandboxClaimCopy"),
        ControllerRoute::Unsupported
    );
    assert_eq!(
        controller_route(
            1,
            Some(true),
            "extensions.agents.x-k8s.io/v1alpha1",
            "SandboxClaim"
        ),
        ControllerRoute::Missing
    );
    assert_eq!(
        controller_route(1, None, NATIVE_POOL_API_VERSION, "SandboxWarmPool"),
        ControllerRoute::Missing
    );

    assert_eq!(
        controller_route(2, Some(true), NATIVE_POOL_API_VERSION, "SandboxWarmPool"),
        ControllerRoute::Missing
    );

    let expected = ControllerIdentity {
        member_namespace: Some("native"),
        parent_namespace: Some("native"),
        uid: Some("uid"),
        deployment: Some("staging"),
    };
    assert!(controller_identity_matches(
        expected, expected, true, false, false
    ));
    assert!(!controller_identity_matches(
        expected, expected, true, true, false
    ));
    assert!(!controller_identity_matches(
        expected, expected, true, false, true
    ));
    assert!(controller_identity_matches(
        expected, expected, false, true, true
    ));
    for wrong in [
        ControllerIdentity {
            member_namespace: Some("foreign"),
            ..expected
        },
        ControllerIdentity {
            parent_namespace: Some("foreign"),
            ..expected
        },
        ControllerIdentity {
            uid: Some("replacement"),
            ..expected
        },
        ControllerIdentity {
            deployment: None,
            ..expected
        },
    ] {
        assert!(!controller_identity_matches(
            wrong, expected, true, false, false
        ));
    }
}
