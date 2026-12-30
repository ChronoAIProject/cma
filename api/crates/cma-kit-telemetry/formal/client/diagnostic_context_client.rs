use cma_kit_telemetry::diagnostic_context::{default_labels, request_labels, scoped_context};
use vstd::prelude::*;

verus! {
pub fn check_default_labels() {
    let (route, hash, worker, phase) = default_labels();
    assert(route@ == "none"@ && hash@ == "none"@ && worker@ == "unattributed"@ && phase@ == "unspecified"@); // checks default_label_rule with diagnostic_context::check_default_labels in diagnostic_context::request_and_background_labels_are_exact
}

pub fn check_scoped_context(current: Result<u64, u64>) {
    let observed = scoped_context(current);
    assert(observed == match current { Ok(value) => Some(value), Err(_) => None }); // checks scoped_context_rule with diagnostic_context::check_scoped_context in diagnostic_context::cancellation_and_background_scopes_restore_the_outer_context
}

pub fn check_request_labels(method: &str, template: Option<&str>) {
    let (name, route, worker, phase) = request_labels(method, template);
    let ghost known = method@ == "GET"@ || method@ == "POST"@ || method@ == "PUT"@
        || method@ == "PATCH"@ || method@ == "DELETE"@ || method@ == "HEAD"@ || method@ == "OPTIONS"@;
    let ghost expected_route = match template { Some(value) => value@, None => "unmatched"@ };
    assert(name@ == (if known { method@ } else { "OTHER"@ }) && route@ == expected_route && worker@ == "request"@ && phase@ == "request"@); // checks request_label_rule with diagnostic_context::check_request_labels in diagnostic_context::request_and_background_labels_are_exact
}
}
