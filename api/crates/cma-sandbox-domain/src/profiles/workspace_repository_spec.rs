use super::workspace::{
    workspace_github_authority_rule, workspace_repository_path_rule,
    workspace_repository_reference_rule,
};
verus! {

pub open spec fn workspace_repository_url_rule(
    original: &str,
    parsed: Option<WorkspaceRepositoryUrl<'_>>,
    reference: Option<&str>,
    refusal: Option<WorkspaceRepositoryRefusal>,
) -> bool {
    let valid = match parsed {
        None => false,
        Some(parsed) => {
            &&& parsed.scheme@ == "https"@
            &&& parsed.host is Some && parsed.host->0@ == "github.com"@
            &&& workspace_github_authority_rule(original@, true)
            &&& parsed.username@.len() == 0
            &&& parsed.password is None
            &&& parsed.port is None
            &&& parsed.query is None
            &&& parsed.fragment is None
            &&& parsed.has_segments
            &&& workspace_repository_path_rule(parsed.path@, true)
        },
    };
    if !valid {
        refusal == Some(WorkspaceRepositoryRefusal::Url)
    } else if !workspace_repository_reference_rule(reference, true) {
        refusal == Some(WorkspaceRepositoryRefusal::Reference)
    } else {
        refusal is None
    }
}

} // verus!
