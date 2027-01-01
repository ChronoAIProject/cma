use cma_sandbox_domain::profiles::workspace_repository::{
    workspace_repository_url_refusal, WorkspaceRepositoryRefusal, WorkspaceRepositoryUrl,
};
use vstd::prelude::*;

verus! {

pub fn check_workspace_repository_url_refusal(
    original: &str,
    parsed: Option<WorkspaceRepositoryUrl<'_>>,
    reference: Option<&str>,
) {
    let missing = workspace_repository_url_refusal(original, None, reference);
    let ghost observed = parsed;
    let actual = workspace_repository_url_refusal(original, parsed, reference);
    let ghost clearly_invalid = match observed {
        None => true,
        Some(fields) => fields.host is None || fields.port is Some || fields.query is Some
            || fields.fragment is Some || fields.username@.len() > 0 || !fields.has_segments,
    };
    assert(missing == Some(WorkspaceRepositoryRefusal::Url) && (clearly_invalid ==> actual == Some(WorkspaceRepositoryRefusal::Url))); // checks workspace_repository_url_rule with profile_workspace_repository_client::check_workspace_repository_url_refusal in profile_snapshot_boundary::profile_repository_preserves_url_refusal_precedence
}

} // verus!
