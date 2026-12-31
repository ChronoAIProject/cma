use vstd::prelude::*;

verus! {

pub fn check_first_api_segment(segments: &[&str]) {
    use cma_sandbox_adapter::kube_request_fields::first_api_segment;
    let found = first_api_segment(segments);
    let ghost expected = match found {
        Some(index) => index < segments@.len()
            && (segments@[index as int]@ == "api"@ || segments@[index as int]@ == "apis"@)
            && forall |i: int| 0 <= i < index ==> (#[trigger] segments@[i]@ != "api"@ && segments@[i]@ != "apis"@),
        None => forall |i: int| 0 <= i < segments@.len() ==> (#[trigger] segments@[i]@ != "api"@ && segments@[i]@ != "apis"@),
    };
    assert(expected); // checks first_api_segment_rule with kube_request_fields_client::check_first_api_segment in kube_request_fields::kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_resource_fields() {
    use cma_sandbox_adapter::kube_request_fields::{first_api_segment_rule, kube_resource_fields};
    let segments = ["api", "v1", "namespaces", "fixture", "pods", "name", "log"];
    let fields = kube_resource_fields(&segments);
    proof {
        reveal_strlit("api"); reveal_strlit("v1"); reveal_strlit("namespaces");
        reveal_strlit("fixture"); reveal_strlit("pods"); reveal_strlit("name"); reveal_strlit("log");
        assert(first_api_segment_rule(segments@, Some(0usize)));
    }
    assert(fields.is_some() && fields->Some_0.0@ == "namespace"@ && fields->Some_0.1@ == "pods"@ && fields->Some_0.2.is_some() && fields->Some_0.2->Some_0@ == "log"@ && fields->Some_0.3); // checks kube_resource_fields_rule with kube_request_fields_client::check_kube_resource_fields in kube_request_fields::kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_label(bytes: &[u8]) {
    use cma_sandbox_adapter::kube_request_fields::kube_resource_label_valid;
    let accepted = kube_resource_label_valid(bytes);
    let ghost invalid = exists |i: int| 0 <= i < bytes@.len() && !(97 <= #[trigger] bytes@[i] <= 122 || 48 <= bytes@[i] <= 57 || bytes@[i] == 45 || bytes@[i] == 46 || bytes@[i] == 47);
    assert(accepted == !invalid); // checks kube_resource_label_valid_rule with kube_request_fields_client::check_kube_label in kube_request_fields::kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_verb() {
    use cma_sandbox_adapter::kube_request_fields::kube_request_verb;
    let selected = kube_request_verb("DELETE", false, true);
    proof {
        reveal_strlit("DELETE"); reveal_strlit("GET"); reveal_strlit("HEAD");
        reveal_strlit("POST"); reveal_strlit("PUT"); reveal_strlit("PATCH");
    }
    assert(selected@ == "deletecollection"@); // checks kube_request_verb_rule with kube_request_fields_client::check_kube_verb in kube_request_fields::kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_watch_pair() {
    use cma_sandbox_adapter::kube_request_fields::kube_watch_pair;
    let long = kube_watch_pair("watch=true");
    let short = kube_watch_pair("watch=1");
    let excluded = kube_watch_pair("watch=False");
    proof {
        reveal_strlit("watch=true"); reveal_strlit("watch=1"); reveal_strlit("watch=False");
    }
    assert(long && short && !excluded); // checks kube_watch_pair_rule with kube_request_fields_client::check_kube_watch_pair in kube_request_fields::kube_census_keeps_raw_resource_and_verb_rules
}

pub fn check_kube_census_series(index: usize) {
    use cma_sandbox_adapter::kube_request_fields::kube_census_series;
    let series = kube_census_series(index);
    let first = kube_census_series(0);
    let next = kube_census_series(1);
    let last = kube_census_series(55);
    let done = kube_census_series(56);
    assert((series is Some) == (index < 56));
    assert(first == Some(("sandboxes", "list", "namespace")) && next == Some(("sandboxes", "list", "cluster"))); // checks kube_census_series_rule with kube_request_fields_client::check_kube_census_series in kube_request_fields::startup_series_preserve_resource_verb_scope_order
    assert(last == Some(("persistentvolumeclaims", "delete", "cluster")));
    assert(done is None);
}

}
