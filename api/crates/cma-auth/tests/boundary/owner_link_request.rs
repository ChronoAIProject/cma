use cma_auth::account_access_rules::{
    owner_link_has_required_services, owner_link_previous_matches,
};

#[test]
fn owner_link_requires_any_service_and_exact_previous_text() {
    assert!(!owner_link_has_required_services(0));
    assert!(owner_link_has_required_services(1));
    assert!(owner_link_has_required_services(usize::MAX));
    assert!(owner_link_previous_matches("/current", None));
    assert!(owner_link_previous_matches("/current", Some("/current")));
    assert!(!owner_link_previous_matches("/current", Some("/stale")));
    assert!(!owner_link_previous_matches("/current", Some("/current/")));
}

#[test]
fn owner_link_requires_verified_owner_and_sandbox_access() {
    use cma_auth::account_access_rules::allows_retained_owner_access;

    assert!(allows_retained_owner_access(true, true));
    assert!(!allows_retained_owner_access(false, true));
    assert!(!allows_retained_owner_access(true, false));
    assert!(!allows_retained_owner_access(false, false));
}
