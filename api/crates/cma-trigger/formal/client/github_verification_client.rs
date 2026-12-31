use cma_trigger::nyxid::github::verification_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_github_verification_connection(retained: &str, requested: &str) {
    assert("bad/id"@ != "requested"@) by(compute);
    let invalid_retained = github_verification_connection(Some("bad/id"),Some("requested"));
    assert(invalid_retained is Some && invalid_retained->0@ == "bad/id"@); // checks github_verification_connection_result with check_github_verification_connection in github_owner_repository_does_not_recover_from_an_invalid_retained_id
    let explicit = github_verification_connection(None,Some(requested));
    assert(explicit is Some && explicit->0@ == requested@);
    let no_preference = github_verification_connection(None,None);
    assert(no_preference is None);
    let retained = github_verification_connection(Some(retained),None);
    assert(retained is Some);
}

pub fn check_github_verification_scope(catalog_valid: bool, active: bool, recorded_repo: bool) {
    let legacy_without_repo = github_verification_scope(None,true,true,false);
    assert(legacy_without_repo is Refused); // checks github_verification_scope_result with check_github_verification_scope in github_owner_scope_checks_compatibility_and_exact_binding_before_live_observation
    let compatibility = github_verification_scope(None,true,true,true);
    assert(compatibility is Read);
    let write = github_verification_scope(Some(true),catalog_valid,active,recorded_repo);
    assert(write is PublicWrite);
    let read = github_verification_scope(Some(false),catalog_valid,active,recorded_repo);
    assert(read is Read);
}
}
