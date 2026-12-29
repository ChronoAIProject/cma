use cma_runtime_wire::github_repository_scope::{
    repository_scope_label_rule, repository_scope_membership_rule,
    GithubRepositoryScopeNeed::{PublicRepo, Repo},
};
use cma_runtime_wire::github_repository_scope::{
    management_url_fields_valid, repository_slug_valid, valid_slug_component, ManagementUrl,
};

verus! {

spec fn expected_repo_part(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() < 101 && bytes != seq![46u8] && bytes != seq![46u8, 46u8]
        && !exists |i: int| 0 <= i < bytes.len() && {
            let byte = #[trigger] bytes[i];
            !(48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
                || byte == 46 || byte == 95 || byte == 45)
        }
}

pub fn check_repository_component(part: &[u8]) {
    let actual = valid_slug_component(part);
    assert(actual == expected_repo_part(part@)); // checks repository_component_rule with check_repository_component in scopes::repository_management_route_validates_its_complete_shape
}

pub fn check_repository_slug(repo: &str) {
    let actual = repository_slug_valid(repo);
    let ghost bytes = repo.spec_bytes();
    let ghost accepted = exists |index: int| 0 <= index < bytes.len() && #[trigger] bytes[index] == 47
        && expected_repo_part(bytes.take(index)) && expected_repo_part(bytes.skip(index + 1));
    assert(actual == accepted); // checks repository_slug_rule with check_repository_slug in scopes::repository_management_route_validates_its_complete_shape
}

pub fn check_management_url(fields: ManagementUrl<'_>, connection: &str) {
    let ghost missing = fields.scheme@ != "https"@ || fields.host.is_none()
        || fields.username@ != ""@ || fields.password.is_some() || fields.query.is_some()
        || fields.fragment.is_some() || fields.path@ != "/keys/"@ + connection@;
    let actual = management_url_fields_valid(fields, connection);
    assert(actual == !missing); // checks management_url_fields_rule with check_management_url in scopes::repository_management_route_validates_its_complete_shape
}

pub fn check_repository_scope_label() {
    let public_label = PublicRepo.as_str();
    let repo_label = Repo.as_str();
    assert(public_label@ == "public_repo"@ && repo_label@ == "repo"@); // checks repository_scope_label_rule with check_repository_scope_label in scopes::repository_scope_labels_are_exact
}

pub fn check_repository_scope_membership(scopes: &[&str]) {
    let public_accepted = PublicRepo.is_satisfied_by(scopes);
    let repo_accepted = Repo.is_satisfied_by(scopes);
    let ghost repo = exists |i: int| 0 <= i < scopes@.len() && (#[trigger] scopes@[i])@ == "repo"@;
    let ghost public = exists |i: int| 0 <= i < scopes@.len() && (#[trigger] scopes@[i])@ == "public_repo"@;
    assert(repo_accepted == repo && public_accepted == (repo || public)); // checks repository_scope_membership_rule with check_repository_scope_membership in scopes::repository_scope_membership_uses_exact_tokens_in_any_position
}

proof fn repository_scope_literals() {
    assert(repository_scope_label_rule(PublicRepo, "public_repo"));
    assert(repository_scope_label_rule(Repo, "repo"));
    assert(!repository_scope_label_rule(PublicRepo, "repo"));
    assert(!repository_scope_label_rule(Repo, "public_repo"));

    assert(!repository_scope_membership_rule(PublicRepo, seq![]));
    assert(!repository_scope_membership_rule(PublicRepo, seq!["Repo", " public_repo"]));
    assert(repository_scope_membership_rule(PublicRepo, seq!["other", "other", "public_repo"]));
    assert(!repository_scope_membership_rule(Repo, seq!["other", "other", "public_repo"]));
    assert(repository_scope_membership_rule(Repo, seq!["other", "public_repo", "repo"]));
}

}
