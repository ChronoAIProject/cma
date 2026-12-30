use cma_trigger::nyxid::github::{rules::*, verification_rules::*};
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

pub fn check_github_verification_scope(catalog: &[u8], active: bool, scopes: &[&str]) {
    let catalog_id: &[u8] = &[b'c'];
    let unrelated = ["public_repo"];
    assert("repo"@ != "public_repo"@) by(compute);
    assert(unrelated@[0]@ == "public_repo"@);
    let legacy_without_repo = github_verification_scope(None,catalog_id,true,&unrelated);
    assert(legacy_without_repo is Refused); // checks github_verification_scope_result with check_github_verification_scope in github_owner_scope_checks_compatibility_and_exact_binding_before_live_observation
    assert(catalog_id@[0] == b'c');
    assert(github_token_shape(catalog_id,GitHubTokenKind::BrowserId));
    assert forall|i:int| 0 <= i < catalog_id@.len() implies
        github_token_byte(#[trigger] catalog_id@[i],GitHubTokenKind::BrowserId) by {
            assert(i == 0);
        }
    let recorded = ["repo"];
    assert(recorded@[0]@ == "repo"@);
    assert(exists|i:int| 0 <= i < recorded@.len() && (#[trigger] recorded@[i])@ == "repo"@);
    let compatibility = github_verification_scope(None,catalog_id,true,&recorded);
    assert(compatibility is Read);
    let write = github_verification_scope(Some(true),catalog,active,scopes);
    assert(write is PublicWrite);
    let read = github_verification_scope(Some(false),catalog,active,scopes);
    assert(read is Read);
}
}
