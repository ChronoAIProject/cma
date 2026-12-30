use cma_sandbox_ops::credential_material_rules::*;

verus! {
pub fn check_github_connection_matches_rule(service: &str, admitted: &str, route: &str) {
    let result = github_connection_matches(service, admitted, route);
    assert(result ==> service@ == "api-github"@ && admitted@ == route@);
    let result = github_connection_matches("api-github", "one", "one");
    assert(result);
    let result = github_connection_matches("api-github", "one", "other");
    assert(!result); // checks github_connection_matches_rule with check_github_connection_matches_rule in credential_material::github_connection_matches_rule
}
pub fn check_repository_scope_matches_rule(admitted: Option<RepositoryBinding<'_>>) {
    let ghost absent = admitted.is_none();
    let result = repository_scope_matches(admitted, None);
    assert(result == absent);
    let admitted = repository_scope_matches(None, None);
    assert(admitted);
    let allowed = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
    );
    assert(allowed);
    let refused = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
        Some(RepositoryBinding { repository: "owner/repo", public: false }),
    );
    assert(!refused); // checks repository_scope_matches_rule with check_repository_scope_matches_rule in credential_material::repository_scope_matches_rule
}
pub fn check_credential_route_allowed_rule(managed: bool, route: Option<bool>) {
    let result = credential_route_allowed(managed, route);
    assert(result && route.is_some() ==> managed && route.unwrap());
    let allowed = credential_route_allowed(true, Some(true));
    assert(allowed);
    let refused = credential_route_allowed(false, Some(true));
    assert(!refused); // checks credential_route_allowed_rule with check_credential_route_allowed_rule in credential_material::credential_route_allowed_rule
}
pub fn check_material_digest_matches_rule(expected: &str, observed: &str) {
    let result = material_digest_matches(expected, observed);
    assert(result ==> expected@ == observed@);
    let result = material_digest_matches("provided-same", "provided-same");
    assert(result);
    let result = material_digest_matches("provided-same", "provided-other");
    assert(!result); // checks material_digest_matches_rule with check_material_digest_matches_rule in credential_material::material_digest_matches_rule
}
}
