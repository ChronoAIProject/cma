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

#[test]
fn service_account_reads_require_the_current_owner() {
    use cma_auth::account_access_rules::{service_account_read, ServiceAccountRead};

    assert_eq!(
        service_account_read(true, false, "owner", None),
        ServiceAccountRead::DirectKey
    );
    assert_eq!(
        service_account_read(false, true, "owner", Some("owner")),
        ServiceAccountRead::RetainedOwner
    );
    assert_eq!(
        service_account_read(false, true, "owner", Some("other")),
        ServiceAccountRead::Forbidden
    );
    assert_eq!(
        service_account_read(false, false, "owner", Some("owner")),
        ServiceAccountRead::Forbidden
    );
    assert_eq!(
        service_account_read(false, true, "owner", None),
        ServiceAccountRead::Forbidden
    );
}

#[test]
fn service_account_limits_direct_key_management_destinations() {
    use cma_auth::account_access_rules::service_account_management_path;

    assert!(service_account_management_path(
        false,
        "/dashboard",
        Some("a"),
        Some("b")
    ));
    assert!(service_account_management_path(
        true,
        "/settings/consents",
        None,
        None
    ));
    assert!(!service_account_management_path(
        true,
        "/settings/consents/",
        None,
        None
    ));
    assert!(!service_account_management_path(
        true,
        "/settings/consents",
        Some(""),
        None
    ));
    assert!(!service_account_management_path(
        true,
        "/settings/consents",
        None,
        Some("")
    ));
}

#[test]
fn service_account_session_requires_same_live_owner() {
    use cma_auth::account_access_rules::service_account_session;

    assert!(service_account_session("owner", "owner", Some(1)));
    assert!(!service_account_session("owner", "other", Some(1)));
    assert!(!service_account_session("owner", "owner", Some(0)));
    assert!(!service_account_session("owner", "owner", None));
}

#[test]
fn provider_management_link_requires_exact_https_origin() {
    use cma_auth::account_access_rules::{service_account_provider_origin, ServiceOrigin};

    let provider = ServiceOrigin {
        scheme: "https",
        host: "provider.test",
        port: 443,
    };
    let other_port = ServiceOrigin {
        port: 8443,
        ..provider
    };
    let other_host = ServiceOrigin {
        host: "other.test",
        ..provider
    };
    let http = ServiceOrigin {
        scheme: "http",
        ..provider
    };
    let blob = ServiceOrigin {
        scheme: "blob",
        ..provider
    };
    assert!(service_account_provider_origin(
        &provider, &provider, "", None
    ));
    assert!(!service_account_provider_origin(
        &other_port,
        &provider,
        "",
        None
    ));
    assert!(!service_account_provider_origin(
        &other_host,
        &provider,
        "",
        None
    ));
    assert!(!service_account_provider_origin(&http, &http, "", None));
    assert!(!service_account_provider_origin(&blob, &provider, "", None));
    assert!(!service_account_provider_origin(
        &provider, &provider, "a", None
    ));
    assert!(!service_account_provider_origin(
        &provider,
        &provider,
        "",
        Some("")
    ));
}
