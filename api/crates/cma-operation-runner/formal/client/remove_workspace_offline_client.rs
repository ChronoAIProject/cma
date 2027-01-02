use cma_operation_runner::fenced_timeout::remove_workspace_offline::*;
use vstd::prelude::*;

verus! {

pub fn directory_segment_refuses_dot_and_slash() {
    let dot = removal_directory_segment(".");
    let slash = removal_directory_segment("a/b");
    let accepted = removal_directory_segment("a");
    proof {
        reveal_strlit(".");
        reveal_strlit("..");
        reveal_strlit("a/b");
        reveal_strlit("a");
        assert(!removal_segment_character("a/b"@[1]));
        assert(forall |i: int| 0 <= i < "a"@.len() ==> removal_segment_character(#[trigger] "a"@[i]));
    }
    assert(!dot && !slash && accepted); // checks removal_directory_segment_result with remove_workspace_offline_client::directory_segment_refuses_dot_and_slash in remove_workspace_offline::directory_segment_keeps_only_one_safe_component
}

pub fn directory_root_refuses_invalid_name_and_foreign_path() {
    let accepted = removal_directory_root("/home/cma/", "project", true, "/home/cma/project");
    let name = removal_directory_root("/home/cma/", "project", false, "/home/cma/project");
    let path = removal_directory_root("/home/cma/", "project", true, "/home/cma/other");
    proof {
        reveal_strlit("/home/cma/");
        reveal_strlit("project");
        reveal_strlit("/home/cma/project");
        reveal_strlit("/home/cma/other");
        assert("/home/cma/project"@ =~= "/home/cma/"@ + "project"@);
        assert("/home/cma/other"@ != "/home/cma/"@ + "project"@);
    }
    assert(accepted && !name && !path); // checks removal_directory_root_result with remove_workspace_offline_client::directory_root_refuses_invalid_name_and_foreign_path in remove_workspace_offline::directory_root_binds_the_validated_name
}

pub fn worktree_path_requires_a_positive_ordinal_and_exact_text(root: &str, name: &str, path: &str) {
    let live = removal_directory_worktree(root, name, Some(1), path);
    let zero = removal_directory_worktree(root, name, Some(0), path);
    let absent = removal_directory_worktree(root, name, None, path);
    let ghost expected = (live <==> path@ == root@ + "/.worktrees/"@ + name@) && !zero && !absent;
    assert(expected); // checks removal_directory_worktree_result with remove_workspace_offline_client::worktree_path_requires_a_positive_ordinal_and_exact_text in remove_workspace_offline::worktree_path_binds_the_root_and_exact_name
}

pub fn home_identity_distinguishes_all_observations() {
    let ready = removal_home_identity::<u64, u64>(Some(Ok(73)));
    let missing = removal_home_identity::<u64, u64>(None);
    let corrupt = removal_home_identity::<u64, u64>(Some(Err(54)));
    assert(ready == Ok(73) && missing == Err(RemovalHomeError::NotReady) && corrupt == Err(RemovalHomeError::Corrupt(54))); // checks removal_home_identity_result with remove_workspace_offline_client::home_identity_distinguishes_all_observations in remove_workspace_offline::home_identity_preserves_missing_corrupt_and_exact
}

}
