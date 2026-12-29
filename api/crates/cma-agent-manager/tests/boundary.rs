use cma_agent_manager::{
    dependency_failure, inventory_route, next_backoff, readiness_failure, restart_delay,
    MAX_CHECK_AGE_SECONDS, RESTART_WINDOW_SECONDS,
};
use http::{Method, Request};

fn route(method: Method, uri: &str) -> Option<&'static str> {
    let request = Request::builder().method(method).uri(uri).body(()).unwrap();
    inventory_route(&request)
}

#[test]
fn public_inventory_route_matches_exact_methods_paths_and_query_forms() {
    for (method, uri, expected) in [
        (Method::GET, "/api/v1/agents", Some("/api/v1/agents")),
        (Method::HEAD, "/api/v1/agents", Some("/api/v1/agents")),
        (
            Method::GET,
            "/api/v1/agents/provenance",
            Some("/api/v1/agents/provenance"),
        ),
        (
            Method::HEAD,
            "/api/v1/agents/provenance?limit=50",
            Some("/api/v1/agents/provenance"),
        ),
        (Method::GET, "/api/v1/sandboxes", Some("/api/v1/sandboxes")),
        (
            Method::HEAD,
            "/api/v1/sandboxes?limit=100&exclude_retired=true",
            Some("/api/v1/sandboxes"),
        ),
        (Method::POST, "/api/v1/agents", None),
        (Method::DELETE, "/api/v1/sandboxes", None),
        (Method::OPTIONS, "/api/v1/sandboxes", None),
        (Method::from_bytes(b"get").unwrap(), "/api/v1/agents", None),
        (
            Method::from_bytes(b"Head").unwrap(),
            "/api/v1/agents/provenance",
            None,
        ),
        (Method::GET, "/api/v1/agents/", None),
        (Method::GET, "/api/v1/agents/agt_fixture", None),
        (Method::HEAD, "/api/v1/sandboxes/sbx_fixture", None),
        (Method::GET, "/api/v1/Agents", None),
        (Method::GET, "/api/v1/%61gents", None),
        (
            Method::GET,
            "/api/v1/sandboxes?path=/api/v1/agents",
            Some("/api/v1/sandboxes"),
        ),
        (
            Method::HEAD,
            "https://fixture.example/api/v1/agents?limit=1",
            Some("/api/v1/agents"),
        ),
    ] {
        assert_eq!(route(method, uri), expected, "{uri}");
    }
}

#[test]
fn readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure() {
    assert_eq!(MAX_CHECK_AGE_SECONDS, 5);
    assert_eq!(dependency_failure(None, None), Some("pending"));
    assert_eq!(dependency_failure(Some(4_999_999_999), None), None);
    assert_eq!(
        dependency_failure(Some(4_999_999_999), Some("deadline")),
        Some("deadline"),
    );
    assert_eq!(
        dependency_failure(Some(5_000_000_000), Some("deadline")),
        Some("stale"),
    );
    assert_eq!(readiness_failure(false, true), None);
    assert_eq!(readiness_failure(false, false), Some("workers"));
    assert_eq!(readiness_failure(true, true), Some("store"));
    assert_eq!(readiness_failure(true, false), Some("store"));
}

#[test]
fn restart_backoff_is_limited_at_the_fifth_failure() {
    assert_eq!(RESTART_WINDOW_SECONDS, 60);
    assert_eq!(restart_delay(4, 8), ("backoff", 8));
    assert_eq!(restart_delay(5, 8), ("restart_limited", 60));
    assert_eq!(restart_delay(6, 16), ("restart_limited", 60));
    assert_eq!([1, 2, 4, 8, 16].map(next_backoff), [2, 4, 8, 16, 16]);
    assert_eq!(next_backoff(u64::MAX), 16);
}
