use cma_sandbox_ops::agent_worker::direct_open_rules::direct_open_hydration;

#[test]
fn only_an_exact_unavailable_cache_miss_requests_hydration() {
    assert!(direct_open_hydration(Some(b"unknown runtime boot-a")));
    assert!(direct_open_hydration(Some(b"unknown runtime ")));
    assert!(!direct_open_hydration(Some(b"unknown runtime")));
    assert!(!direct_open_hydration(Some(
        b"wrong: unknown runtime boot-a"
    )));
    assert!(!direct_open_hydration(None));
}
