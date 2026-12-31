use cma_auth::rules::creation_refusal_headers;
use vstd::prelude::*;

verus! {

pub fn check_creation_refusal_headers(enabled: bool, method: &str, path: &str, routes: &[&str]) {
    let actual = creation_refusal_headers(enabled, method, path, routes, "x-test", "record");
    let accepted = creation_refusal_headers(true, "POST", "/create", &["/create"], "x-test", "record");
    let disabled = creation_refusal_headers(false, "POST", "/create", &["/create"], "x-test", "record");
    let read = creation_refusal_headers(true, "GET", "/create", &["/create"], "x-test", "record");
    let other = creation_refusal_headers(true, "POST", "/other", &["/create"], "x-test", "record");
    assert((actual matches Some(headers) ==> enabled && method@ == "POST"@ && headers.evidence_name@ == "x-test"@ && headers.evidence_value@ == "record"@ && headers.cache_control@ == "no-store"@) && (accepted matches Some(headers) && headers.evidence_name@ == "x-test"@ && headers.evidence_value@ == "record"@ && headers.cache_control@ == "no-store"@) && disabled is None && read is None && other is None); // checks creation_refusal_headers_rule with creation_refusal_client::check_creation_refusal_headers in creation_refusal::creation_refusal_headers_require_enabled_matching_post
}

}
