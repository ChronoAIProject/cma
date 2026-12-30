use cma_sandbox_ops::credential_material_rules::*;

#[test]
fn github_connection_matches_rule() {
    assert!(github_connection_matches("api-github", "one", "one"));
    assert!(!github_connection_matches("github", "one", "one"));
    assert!(!github_connection_matches("api-github", "one", "other"));
}

#[test]
fn repository_scope_matches_rule() {
    let binding = |repository, public| Some(RepositoryBinding { repository, public });
    assert!(repository_scope_matches(None, None));
    assert!(repository_scope_matches(
        binding("owner/repo", true),
        binding("owner/repo", true)
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", true),
        binding("owner/repo", false)
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", true),
        binding("foreign/repo", true)
    ));
    assert!(!repository_scope_matches(binding("owner/repo", true), None));
}

#[test]
fn credential_route_allowed_rule() {
    assert!(credential_route_allowed(true, Some(true)));
    assert!(!credential_route_allowed(false, Some(true)));
    assert!(!credential_route_allowed(true, Some(false)));
    assert!(credential_route_allowed(false, None));
}

#[test]
fn material_digest_matches_rule() {
    assert!(material_digest_matches("provided-same", "provided-same"));
    assert!(!material_digest_matches("provided-same", "provided-other"));
    assert!(!material_digest_matches("provided-same", "same"));
}
