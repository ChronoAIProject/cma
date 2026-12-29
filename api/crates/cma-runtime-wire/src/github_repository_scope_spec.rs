pub use validation::{management_url_fields_valid, repository_slug_valid, valid_slug_component, ManagementUrl};

verus! {

pub open spec fn repository_scope_label_rule(need: GithubRepositoryScopeNeed, label: &str) -> bool {
    let expected = match need {
        GithubRepositoryScopeNeed::PublicRepo => "public_repo",
        GithubRepositoryScopeNeed::Repo => "repo",
    };
    label@ == expected@
}

pub open spec fn repository_scope_membership_rule(
    need: GithubRepositoryScopeNeed,
    scopes: Seq<&str>,
) -> bool {
    exists |i: int| 0 <= i < scopes.len() && {
        let scope = #[trigger] scopes[i];
        scope@ == "repo"@ || (need is PublicRepo && scope@ == "public_repo"@)
    }
}

}
