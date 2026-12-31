use cma_sandbox_domain::profiles::workspace_checks::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_profile_name() {
    let missing = || -> (segment: Option<String>) ensures segment is None { None };
    let missing_repository = workspace_profile_name("", true, missing);
    let missing_name = workspace_profile_name("", false, missing);
    proof { reveal_strlit(""); }
    let expected = match missing_name {
        Err(WorkspaceNameRefusal::Name) => true,
        _ => false,
    };
    assert(expected); // checks workspace_profile_name_rule with workspace_checks_client::check_workspace_profile_name in profile_snapshot_boundary::workspace_profile_name_prefers_explicit_and_strips_git_suffix
    assert(missing_repository is Err);
}

} // verus!
