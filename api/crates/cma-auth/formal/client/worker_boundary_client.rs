use cma_auth::rules::{worker_auth_required_code, worker_route_matches};
use vstd::prelude::*;

verus! {

pub fn check_worker_route(path: &str, classifier: &str, audit: &str, runtime: &str) {
    let matched = worker_route_matches(path, classifier, audit, runtime);
    assert(matched <==> (path@ =~= classifier@ || path@ =~= audit@ || path@ =~= runtime@));
    let reader = worker_route_matches("/read", "/classify", "/audit", "/read");
    let longer = worker_route_matches("/read/extra", "/classify", "/audit", "/read");
    assert(reader && !longer); // checks worker_route_rule with check_worker_route in worker_boundary::worker_routes_match_exact_paths
}

pub fn check_worker_auth_required() {
    let reader = worker_auth_required_code(true);
    let classifier = worker_auth_required_code(false);
    assert(reader@ == "runtime_switch_auth_required"@ && classifier@ == "worker_classifier_auth_required"@); // checks worker_auth_required_rule with check_worker_auth_required in worker_boundary::worker_auth_required_uses_the_route_specific_code
}

}
