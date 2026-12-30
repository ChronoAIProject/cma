verus! {
pub open spec fn github_connection_matches_rule(service: &str, admitted: &str, route: &str, result: bool) -> bool {
    result == (service@ == "api-github"@ && admitted@ == route@)
}
pub open spec fn repository_scope_matches_rule(admitted: Option<RepositoryBinding>, route: Option<RepositoryBinding>, result: bool) -> bool {
    result == ((admitted.is_none() && route.is_none()) || (admitted.is_some() && route.is_some()
        && admitted.unwrap().repository@ == route.unwrap().repository@ && admitted.unwrap().public == route.unwrap().public))
}
pub open spec fn credential_route_allowed_rule(managed: bool, route_valid: Option<bool>, result: bool) -> bool {
    result == (route_valid.is_none() || managed && route_valid == Some(true))
}
pub open spec fn material_digest_matches_rule(expected: &str, observed: &str, result: bool) -> bool {
    result == (expected@ == observed@)
}
}
