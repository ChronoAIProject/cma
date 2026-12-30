use cma_auth::account_access_rules::{
    allows_retained_owner_access, owner_link_has_required_services, owner_link_previous_matches,
    owner_link_service_scope, owner_link_public_origin, owner_link_length_allowed,
};
use vstd::prelude::*;

verus! {

pub fn check_owner_link_services(count: usize) {
    let allowed = owner_link_has_required_services(count);
    let empty = owner_link_has_required_services(0);
    let single = owner_link_has_required_services(1);
    assert((allowed ==> count > 0) && !empty && single); // checks owner_link_requires_services_rule with check_owner_link_services in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
}

pub fn check_owner_link_previous(current: &str, previous: Option<&str>) {
    let matches = owner_link_previous_matches(current, previous);
    let fresh = owner_link_previous_matches("/current", None);
    let same = owner_link_previous_matches("/current", Some("/current"));
    let stale = owner_link_previous_matches("/current", Some("/stale"));
    proof {
        reveal_strlit("/current");
        reveal_strlit("/stale");
    }
    assert((matches ==> (previous matches Some(prior) ==> prior@ == current@))
        && fresh && same && !stale); // checks owner_link_previous_matches_rule with check_owner_link_previous in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
}

pub fn check_retained_owner_access() {
    let eligible = allows_retained_owner_access(true, true);
    let other = allows_retained_owner_access(false, true);
    let no_access = allows_retained_owner_access(true, false);
    assert(eligible && !other && !no_access); // checks retained_owner_access_rule with check_retained_owner_access in owner_link_request::owner_link_requires_verified_owner_and_sandbox_access
}


pub fn check_owner_link_scope(required: &[&str], reported: &[&str], missing: &[&str]) {
    let allowed = owner_link_service_scope(required, reported, missing);
    let exact = owner_link_service_scope(&["api", "catalog"], &["api", "catalog"], &["catalog"]);
    let no_missing = owner_link_service_scope(&["api"], &["api"], &[]);
    let foreign = owner_link_service_scope(&["api"], &["api"], &["foreign"]);
    let wrong_keys = owner_link_service_scope(&["api"], &["foreign"], &[]);
    let incomplete = owner_link_service_scope(&["api", "catalog"], &["api"], &[]);
    let empty = owner_link_service_scope(&[], &[], &[]);
    proof {
        reveal_strlit("api");
        reveal_strlit("catalog");
        reveal_strlit("foreign");
    }
    assert((allowed ==> required@.len() == reported@.len()
                && forall|i: int| 0 <= i < required@.len() ==> #[trigger] reported@[i]@ == required@[i]@
                && forall|i: int| 0 <= i < missing@.len() ==>
                    exists|j: int| 0 <= j < required@.len() && #[trigger] required@[j]@ == #[trigger] missing@[i]@)
        && exact && no_missing && !foreign && !wrong_keys && !incomplete && !empty); // checks owner_link_service_scope_rule with check_owner_link_scope in owner_link_request::owner_link_scope_requires_exact_selection_and_subset
}

pub fn check_owner_link_origin(scheme: &str, path: &str, actual: &str, configured: &str) {
    let allowed = owner_link_public_origin(scheme, path, actual, configured);
    let root = owner_link_public_origin("https", "/", "https://cma.test", "https://cma.test");
    let wrong_scheme = owner_link_public_origin("http", "/", "http://cma.test", "http://cma.test");
    let wrong_path = owner_link_public_origin("https", "/extra", "https://cma.test", "https://cma.test");
    let wrong_origin = owner_link_public_origin("https", "/", "https://cma.test", "https://other.test");
    proof {
        reveal_strlit("https");
        reveal_strlit("http");
        reveal_strlit("/");
        reveal_strlit("/extra");
        reveal_strlit("https://cma.test");
        reveal_strlit("https://other.test");
    }
    assert((allowed ==> scheme@ == "https"@ && path@ == "/"@ && actual@ == configured@)
        && root && !wrong_scheme && !wrong_path && !wrong_origin); // checks owner_link_public_origin_rule with check_owner_link_origin in owner_link_request::owner_link_origin_and_rendered_length_are_exact
}

pub fn check_owner_link_length(bytes: usize) {
    let allowed = owner_link_length_allowed(bytes);
    let edge = owner_link_length_allowed(7500);
    let too_long = owner_link_length_allowed(7501);
    assert(allowed == (bytes <= 7500) && edge && !too_long); // checks owner_link_length_rule with check_owner_link_length in owner_link_request::owner_link_origin_and_rendered_length_are_exact
}

}
