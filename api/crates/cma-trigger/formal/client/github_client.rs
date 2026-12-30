use cma_trigger::nyxid::github::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_github_token() {
    let parent = github_token_valid(b"..", GitHubTokenKind::RepositoryComponent);
    assert(!parent); // checks github_token_result with check_github_token in github_provider_tokens_pin_path_and_scope_grammar
    let scope = github_token_valid(b"a", GitHubTokenKind::Scope);
    assert(scope);
    let invalid = github_token_valid(b"x/y", GitHubTokenKind::BrowserId);
    assert(!invalid);
}

pub fn check_github_account(id: u64) {
    let absent = github_account_valid(0, b"a");
    assert(!absent); // checks github_account_result with check_github_account in github_account_read_keeps_optional_live_observation
    let present = github_account_valid(7, b"a");
    assert(present);
    let value = github_account_valid(id, b"a");
    assert(id != 0 ==> value);
}

pub fn check_github_header() {
    let headers = [Some("repo"), Some("public_repo")];
    assert(headers@[0] == Some("repo") && headers@[1] == Some("public_repo"));
    let duplicate = github_header_text(&headers);
    assert(duplicate is None); // checks github_header_result with check_github_header in github_scope_header_preserves_typed_refusals
    let one = [Some("repo")];
    assert(one@[0] == Some("repo"));
    let exact = github_header_text(&one);
    assert(exact == Some("repo"));
    let missing: [Option<&str>; 1] = [None];
    assert(missing@[0] is None);
    let nontext = github_header_text(&missing);
    assert(nontext is None);
}

pub fn check_github_scope_set() {
    let scopes: [&[u8]; 101] = [b"a"; 101];
    let over = github_scope_set_valid(&scopes);
    assert(!over); // checks github_scope_set_result with check_github_scope_set in github_scope_header_preserves_typed_refusals
    let one: [&[u8]; 1] = [b"a"];
    assert(one@[0]@ =~= b"a"@);
    let exact = github_scope_set_valid(&one);
    assert(exact);
}

pub fn check_github_accepted_scopes() {
    let public = github_accepted_scopes(true);
    assert(public@.len() == 2 && public@[0]@ == "public_repo"@ && public@[1]@ == "repo"@); // checks github_accepted_scopes_result with check_github_accepted_scopes in github_scope_uses_exact_requirements
    let private = github_accepted_scopes(false);
    assert(private@.len() == 1 && private@[0]@ == "repo"@);
}

pub fn check_github_scope_intersection() {
    let wanted = ["repo"];
    let near = ["repo:status"];
    assert(wanted@[0] == "repo" && near@[0] == "repo:status");
    assert("repo"@ != "repo:status"@) by(compute);
    assert forall|j:int,k:int| 0 <= j < near@.len() && 0 <= k < wanted@.len()
        implies (#[trigger] near@[j])@ != (#[trigger] wanted@[k])@ by {
        assert(j == 0 && k == 0);
    }
    let denied = github_scope_intersection(&wanted,&near);
    assert(!denied); // checks github_scope_intersection_result with check_github_scope_intersection in github_scope_uses_exact_requirements
    assert(exists|j:int,k:int| 0 <= j < wanted@.len() && 0 <= k < wanted@.len()
        && (#[trigger] wanted@[j])@ == (#[trigger] wanted@[k])@);
    let exact = github_scope_intersection(&wanted,&wanted);
    assert(exact);
}

}
