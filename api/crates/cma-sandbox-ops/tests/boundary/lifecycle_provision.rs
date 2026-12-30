use cma_sandbox_ops::lifecycle_provision_rules::*;

#[test]
fn lifecycle_ready_agent_rule() {
    assert!(lifecycle_ready_agent(true, false));
    assert!(!lifecycle_ready_agent(true, true));
    assert!(!lifecycle_ready_agent(false, false));
}
#[test]
fn lifecycle_pool_rule() {
    assert_eq!(lifecycle_pool(false, true), LifecyclePool::Machine);
    assert_eq!(lifecycle_pool(false, false), LifecyclePool::Agent);
    assert_eq!(lifecycle_pool(true, true), LifecyclePool::Existing);
}
#[test]
fn lifecycle_desktop_image_rule() {
    assert_eq!(
        lifecycle_desktop_image(false, true, false),
        DesktopImageChoice::Unavailable
    );
    assert_eq!(
        lifecycle_desktop_image(false, false, true),
        DesktopImageChoice::Unsupported
    );
    assert_eq!(
        lifecycle_desktop_image(true, false, true),
        DesktopImageChoice::RetainedImage
    );
    assert_eq!(
        lifecycle_desktop_image(true, false, false),
        DesktopImageChoice::CapabilityImage
    );
}
#[test]
fn lifecycle_canary_profiles_rule() {
    let exact = CanaryProfiles {
        agent: ("a", 7),
        workspace: ("w", 8),
        sandbox: ("s", 9),
    };
    assert!(lifecycle_canary_profiles(exact, exact));
    assert!(!lifecycle_canary_profiles(
        CanaryProfiles {
            agent: ("a", 6),
            ..exact
        },
        exact
    ));
    assert!(!lifecycle_canary_profiles(
        CanaryProfiles {
            agent: ("other", 7),
            ..exact
        },
        exact
    ));
    assert!(!lifecycle_canary_profiles(
        CanaryProfiles {
            workspace: ("w", 9),
            ..exact
        },
        exact
    ));
    assert!(!lifecycle_canary_profiles(
        CanaryProfiles {
            sandbox: ("other", 9),
            ..exact
        },
        exact
    ));
}
#[test]
fn lifecycle_early_bootstrap_rule() {
    assert!(lifecycle_early_bootstrap(true, false));
    assert!(!lifecycle_early_bootstrap(true, true));
    assert!(!lifecycle_early_bootstrap(false, false));
}
#[test]
fn lifecycle_inherited_scope_rule() {
    assert!(lifecycle_inherited_scope(&[], &[]));
    assert!(lifecycle_inherited_scope(
        &["b", "a", "a"],
        &["a", "b", "c"]
    ));
    assert!(!lifecycle_inherited_scope(&["a", "unknown"], &["a", "b"]));
    assert!(!lifecycle_inherited_scope(&["unknown", "a"], &["a", "b"]));
}
