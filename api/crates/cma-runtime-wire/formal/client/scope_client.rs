use cma_runtime_wire::github_repository_scope::{
    repository_scope_label_rule, repository_scope_membership_rule,
    GithubRepositoryScopeNeed::{PublicRepo, Repo},
};

verus! {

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
