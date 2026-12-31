use cma_auth::account_access_rules::{
    allows_retained_owner_access, owner_link_has_required_services, owner_link_previous_matches,
    owner_link_service_scope, owner_link_public_origin, owner_link_length_allowed,
    service_account_management_path, service_account_read, ServiceAccountRead,
    service_account_provider_origin, service_account_session, ServiceOrigin,
};
use vstd::prelude::*;

verus! {

pub fn check_owner_link_services(count: usize) {
    let allowed = owner_link_has_required_services(count);
    let empty = owner_link_has_required_services(0);
    let single = owner_link_has_required_services(1);
    assert((allowed ==> count > 0) && !empty && single); // checks owner_link_requires_services_rule with owner_link_request_client::check_owner_link_services in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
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
        && fresh && same && !stale); // checks owner_link_previous_matches_rule with owner_link_request_client::check_owner_link_previous in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
}

pub fn check_retained_owner_access() {
    let eligible = allows_retained_owner_access(true, true);
    let other = allows_retained_owner_access(false, true);
    let no_access = allows_retained_owner_access(true, false);
    assert(eligible && !other && !no_access); // checks retained_owner_access_rule with owner_link_request_client::check_retained_owner_access in owner_link_request::owner_link_requires_verified_owner_and_sandbox_access
}


pub fn check_owner_link_scope(required: &str, reported: &str, missing: &str) {
    let allowed = owner_link_service_scope(&[required], &[reported], &[missing]);
    let exact = owner_link_service_scope(&["api"], &["api"], &["api"]);
    let no_missing = owner_link_service_scope(&["api"], &["api"], &[]);
    let foreign = owner_link_service_scope(&["api"], &["api"], &["foreign"]);
    let wrong_keys = owner_link_service_scope(&["api"], &["foreign"], &[]);
    let incomplete = owner_link_service_scope(&["api"], &[], &[]);
    let empty = owner_link_service_scope(&[], &[], &[]);
    proof {
        reveal_strlit("api");
        reveal_strlit("foreign");
    }
    assert((allowed ==> reported@ == required@ && missing@ == required@)
        && exact && no_missing && !foreign && !wrong_keys && !incomplete && !empty); // checks owner_link_service_scope_rule with owner_link_request_client::check_owner_link_scope in owner_link_request::owner_link_scope_requires_exact_selection_and_subset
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
        && root && !wrong_scheme && !wrong_path && !wrong_origin); // checks owner_link_public_origin_rule with owner_link_request_client::check_owner_link_origin in owner_link_request::owner_link_origin_and_rendered_length_are_exact
}

pub fn check_owner_link_length(bytes: usize) {
    let allowed = owner_link_length_allowed(bytes);
    let edge = owner_link_length_allowed(7500);
    let too_long = owner_link_length_allowed(7501);
    assert(allowed == (bytes <= 7500) && edge && !too_long); // checks owner_link_length_rule with owner_link_request_client::check_owner_link_length in owner_link_request::owner_link_origin_and_rendered_length_are_exact
}


pub fn check_service_account_source(retained: bool, subject: &str, authority: Option<&str>) {
    let account = service_account_read(false, retained, subject, authority);
    let key = service_account_read(true, false, "owner", Some("other"));
    let owner = service_account_read(false, true, "owner", Some("owner"));
    let other = service_account_read(false, true, "owner", Some("other"));
    let delegated = service_account_read(false, false, "owner", Some("owner"));
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert((account is RetainedOwner <==>
        retained && (authority matches Some(owner) && owner@ == subject@))
        && key is DirectKey && owner is RetainedOwner
        && other is Forbidden && delegated is Forbidden); // checks service_account_read_rule with owner_link_request_client::check_service_account_source in owner_link_request::service_account_reads_require_the_current_owner
}

pub fn check_service_account_management_path(path: &str, query: Option<&str>, fragment: Option<&str>) {
    let key_can_read = service_account_management_path(true, path, query, fragment);
    let browser = service_account_management_path(false, "/elsewhere", Some("x"), Some("y"));
    let key = service_account_management_path(true, "/settings/consents", None, None);
    let with_query = service_account_management_path(true, "/settings/consents", Some(""), None);
    let with_fragment = service_account_management_path(true, "/settings/consents", None, Some(""));
    proof {
        reveal_strlit("/settings/consents");
    }
    assert((key_can_read <==> path@ == "/settings/consents"@ && query is None && fragment is None)
        && browser && key && !with_query && !with_fragment); // checks service_account_management_path_rule with owner_link_request_client::check_service_account_management_path in owner_link_request::service_account_limits_direct_key_management_destinations
}


pub fn check_service_account_session(owner: &str, stored: &str, remaining: Option<u128>) {
    let actual = service_account_session(owner, stored, remaining);
    let live = service_account_session("owner", "owner", Some(1));
    let expired = service_account_session("owner", "owner", Some(0));
    let mismatched = service_account_session("owner", "other", Some(1));
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert((actual <==> owner@ == stored@ && remaining is Some && remaining->Some_0 > 0)
        && live && !expired && !mismatched); // checks service_account_session_rule with owner_link_request_client::check_service_account_session in owner_link_request::service_account_session_requires_same_live_owner
}

pub fn check_service_account_provider_origin(actual: &ServiceOrigin, expected: &ServiceOrigin) {
    let allowed = service_account_provider_origin(actual, expected, "", None);
    let provider = ServiceOrigin { scheme: "https", host: "provider.test", port: 443 };
    let other_port = ServiceOrigin { scheme: "https", host: "provider.test", port: 8443 };
    let plain = service_account_provider_origin(&provider, &provider, "", None);
    let port_mismatch = service_account_provider_origin(&other_port, &provider, "", None);
    let userinfo = service_account_provider_origin(&provider, &provider, "owner", None);
    proof {
        reveal_strlit("");
        reveal_strlit("owner");
    }
    assert((allowed ==> actual.scheme@ == "https"@ && actual.scheme@ == expected.scheme@
        && actual.host@ == expected.host@ && actual.port == expected.port)
        && plain && !port_mismatch && !userinfo); // checks service_account_provider_origin_rule with owner_link_request_client::check_service_account_provider_origin in owner_link_request::provider_management_link_requires_exact_https_origin
}

}
