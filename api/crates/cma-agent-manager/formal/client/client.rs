use cma_agent_manager::{
    dependency_failure, inventory_route_path, next_backoff, readiness_failure, restart_delay,
};
use vstd::prelude::*;

verus! {

pub fn check_inventory_route(method: &str, path: &str) {
    let route = inventory_route_path(method, path);
    let ghost expected = if path@ == "/api/v1/agents"@ {
        Some("/api/v1/agents"@)
    } else if path@ == "/api/v1/agents/provenance"@ {
        Some("/api/v1/agents/provenance"@)
    } else if path@ == "/api/v1/sandboxes"@ {
        Some("/api/v1/sandboxes"@)
    } else {
        None
    };
    let ghost expected = if method@ == "HEAD"@ || method@ == "GET"@ {
        expected
    } else {
        None
    };
    let ghost observed = match route {
        Some(label) => Some(label@),
        None => None,
    };
    assert(observed == expected); // checks inventory_route_rule as inventory_route_path with check_inventory_route in public_inventory_route_matches_exact_methods_paths_and_query_forms
}

pub fn inventory_route_literals() {
    let agents = inventory_route_path("GET", "/api/v1/agents");
    let provenance = inventory_route_path("HEAD", "/api/v1/agents/provenance");
    let sandbox = inventory_route_path("GET", "/api/v1/sandboxes");
    let trailing_slash = inventory_route_path("GET", "/api/v1/agents/");
    let post = inventory_route_path("POST", "/api/v1/agents");
    reveal_strlit("GET");
    reveal_strlit("HEAD");
    reveal_strlit("POST");
    reveal_strlit("/api/v1/agents");
    reveal_strlit("/api/v1/agents/");
    reveal_strlit("/api/v1/agents/provenance");
    reveal_strlit("/api/v1/sandboxes");

    assert(matches!(agents, Some(label) if label@ == "/api/v1/agents"@));
    assert(matches!(provenance, Some(label) if label@ == "/api/v1/agents/provenance"@));
    assert(matches!(sandbox, Some(label) if label@ == "/api/v1/sandboxes"@));
    assert(trailing_slash.is_none());
    assert(post.is_none());
}

pub fn check_dependency(age_ns: Option<u128>, failure: Option<&'static str>) {
    let result = dependency_failure(age_ns, failure);
    let last_fresh = dependency_failure(Some(4_999_999_999), None);
    let first_stale = dependency_failure(Some(5_000_000_000), Some("deadline"));
    let pending = dependency_failure(None, None);
    assert(age_ns.is_some() && age_ns.unwrap() < 5_000_000_000 ==> result == failure); // checks dependency_rule as dependency_failure with check_dependency in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(last_fresh.is_none());
    assert(matches!(first_stale, Some(reason) if reason@ == "stale"@));
    assert(matches!(pending, Some(reason) if reason@ == "pending"@));
}

pub fn check_readiness(dependency_failed: bool, workers_available: bool) {
    let result = readiness_failure(dependency_failed, workers_available);
    let both_failed = readiness_failure(true, false);
    let worker_failed = readiness_failure(false, false);
    let ready = readiness_failure(false, true);
    assert(result.is_none() == (!dependency_failed && workers_available)); // checks readiness_rule as readiness_failure with check_readiness in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(matches!(both_failed, Some(reason) if reason@ == "store"@));
    assert(matches!(worker_failed, Some(reason) if reason@ == "workers"@));
    assert(ready.is_none());
}

pub fn check_restart_delay(failures: usize, previous: u64) {
    let (label, delay) = restart_delay(failures, previous);
    let limited = restart_delay(5, 8);
    let before_limit = restart_delay(4, 8);
    assert(failures < 5 ==> label@ == "backoff"@ && delay == previous); // checks restart_delay_rule as restart_delay with check_restart_delay in restart_backoff_is_limited_at_the_fifth_failure
    assert(limited.0@ == "restart_limited"@ && limited.1 == 60);
    assert(before_limit.0@ == "backoff"@ && before_limit.1 == 8);
}

pub fn check_next_backoff(previous: u64) {
    let delay = next_backoff(previous);
    let doubled = next_backoff(3);
    let capped = next_backoff(9);
    assert(delay <= 16 && (previous <= 8 ==> delay as int == 2 * previous as int)); // checks next_backoff_rule as next_backoff with check_next_backoff in restart_backoff_is_limited_at_the_fifth_failure
    assert(doubled == 6);
    assert(capped == 16);
}

}
