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

#[test]
fn owner_link_scope_requires_exact_selection_and_subset() {
    use cma_auth::account_access_rules::owner_link_service_scope;

    let required = ["api", "catalog"];
    assert!(owner_link_service_scope(&required, &required, &[]));
    assert!(owner_link_service_scope(&required, &required, &["catalog"]));
    assert!(owner_link_service_scope(&required, &required, &required));
    assert!(!owner_link_service_scope(&[], &[], &[]));
    assert!(!owner_link_service_scope(&required, &["api"], &[]));
    assert!(!owner_link_service_scope(
        &required,
        &["api", "catalog", "foreign"],
        &[]
    ));
    assert!(!owner_link_service_scope(
        &required,
        &["api", "foreign"],
        &[]
    ));
    assert!(!owner_link_service_scope(
        &required,
        &["catalog", "api"],
        &[]
    ));
    assert!(!owner_link_service_scope(
        &required,
        &required,
        &["foreign"]
    ));
    assert!(!owner_link_service_scope(
        &required,
        &required,
        &["api", "foreign"]
    ));
}

#[test]
fn owner_link_origin_and_rendered_length_are_exact() {
    use cma_auth::account_access_rules::{owner_link_length_allowed, owner_link_public_origin};

    assert!(owner_link_public_origin(
        "https",
        "/",
        "https://cma.test",
        "https://cma.test"
    ));
    assert!(!owner_link_public_origin(
        "http",
        "/",
        "http://cma.test",
        "http://cma.test"
    ));
    assert!(!owner_link_public_origin(
        "https",
        "/extra",
        "https://cma.test",
        "https://cma.test"
    ));
    assert!(!owner_link_public_origin(
        "https",
        "/",
        "https://cma.test",
        "https://other.test"
    ));
    assert!(owner_link_length_allowed(7499));
    assert!(owner_link_length_allowed(7500));
    assert!(!owner_link_length_allowed(7501));
    assert!(!owner_link_length_allowed(usize::MAX));
}
