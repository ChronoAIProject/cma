use cma_auth::rules::{worker_auth_required_code, worker_route_matches};

#[test]
fn worker_routes_match_exact_paths() {
    for path in ["/classify", "/audit", "/read"] {
        assert!(worker_route_matches(path, "/classify", "/audit", "/read"));
    }
    for path in ["", "/read/", "/Audit"] {
        assert!(!worker_route_matches(path, "/classify", "/audit", "/read"));
    }
}

#[test]
fn worker_auth_required_uses_the_route_specific_code() {
    assert_eq!(
        worker_auth_required_code(true),
        "runtime_switch_auth_required"
    );
    assert_eq!(
        worker_auth_required_code(false),
        "worker_classifier_auth_required"
    );
}
