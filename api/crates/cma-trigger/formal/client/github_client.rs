use cma_trigger::nyxid::github::rules::*;
use vstd::prelude::*;

verus! {

proof fn single_ascii_token(value: &[u8], kind: GitHubTokenKind)
    requires value@.len() == 1, value@[0] == b'a',
        kind is Scope || kind is AccountLogin,
    ensures github_token_grammar(value,kind),
{
    assert(value@.len() == 1 && value@[0] == b'a');
    assert forall|i:int| 0 <= i < value@.len() implies github_token_byte(#[trigger] value@[i],kind) by {
        assert(i == 0);
    }
}

pub fn check_github_token() {
    let parent = github_token_valid(b"..", GitHubTokenKind::RepositoryComponent);
    assert(!parent); // checks github_token_result with check_github_token in github_provider_tokens_pin_path_and_scope_grammar
    let a = [b'a'];
    assert(a@.len() == 1 && a@[0] == b'a');
    proof { single_ascii_token(&a, GitHubTokenKind::Scope); }
    let scope = github_token_valid(&a, GitHubTokenKind::Scope);
    assert(scope);
    let bad = [b'x', b'/', b'y'];
    assert(bad@.len() == 3 && bad@[1] == b'/');
    assert(!github_token_byte(bad@[1],GitHubTokenKind::BrowserId));
    assert(exists|i:int| 0 <= i < bad@.len() && !github_token_byte(#[trigger] bad@[i],GitHubTokenKind::BrowserId));
    let invalid = github_token_valid(&bad, GitHubTokenKind::BrowserId);
    assert(!invalid);
}

pub fn check_github_account(id: u64) {
    let absent = github_account_valid(0, b"a");
    assert(!absent); // checks github_account_result with check_github_account in github_account_read_keeps_optional_live_observation
    let login = [b'a'];
    assert(login@.len() == 1 && login@[0] == b'a');
    proof { single_ascii_token(&login,GitHubTokenKind::AccountLogin); }
    let present = github_account_valid(7, &login);
    assert(present);
    let value = github_account_valid(id, &login);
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
    let value = [b'a'];
    assert(value@.len() == 1 && value@[0] == b'a');
    let scope: &[u8] = &value;
    proof { single_ascii_token(scope,GitHubTokenKind::Scope); }
    let one: [&[u8]; 1] = [scope];
    assert(one@[0] == scope);
    assert forall|i:int| 0 <= i < 1 implies github_token_grammar(#[trigger] one@[i],GitHubTokenKind::Scope) by {
        assert(i == 0);
    }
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
