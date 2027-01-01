use cma_sandbox_domain::worktree_recovery_identity::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_worktree_add_receipt() {
    let digest = || -> (output: String) ensures output@ == "digest"@ { "digest".to_owned() };
    let matched = worktree_add_identity_matches("", "", "", "digest", digest);
    proof { reveal_strlit(""); reveal_strlit("worktree:"); reveal_strlit(":"); reveal_strlit(":add:v1"); }
    assert(!matched); // checks worktree_add_receipt_rule with worktree_recovery_identity_client::check_worktree_add_receipt in worktree::worktree_recovery_matches_exact_path_and_receipt
    let digest = || -> (output: String) ensures output@ == "digest"@ { "digest".to_owned() };
    let witness = "digest".to_owned();
    proof {
        reveal_strlit("worktree:::add:v1");
        assert(worktree_add_operation_text(""@, ""@) =~= "worktree:::add:v1"@);
        assert(digest.ensures((), witness));
    }
    let matched = worktree_add_identity_matches("worktree:::add:v1", "", "", "digest", digest);
    assert(matched);
}

pub fn check_recorded_worktree_workspace() {
    let empty: &[u8] = &[];
    let name = recorded_worktree_workspace(empty, empty);
    assert(empty@.len() == 0);
    assert(name is None); // checks recorded_worktree_workspace_rule with worktree_recovery_identity_client::check_recorded_worktree_workspace in worktree::worktree_recovery_matches_exact_path_and_receipt
}

pub fn check_worktree_digest_length() {
    let length = worktree_digest_length(258);
    assert(length@ == seq![0u8, 0, 1, 2]); // checks worktree_digest_length_rule with worktree_recovery_identity_client::check_worktree_digest_length in worktree::worktree_recovery_matches_exact_path_and_receipt
}

pub fn check_worktree_digest_inputs() {
    let (tag, frames) = worktree_add_digest_inputs("w", "t", "b");
    proof {
        reveal_strlit("w");
        reveal_strlit("t");
        reveal_strlit("b");
        vstd::string::is_ascii_spec_bytes("w");
        vstd::string::is_ascii_spec_bytes("t");
        vstd::string::is_ascii_spec_bytes("b");
    }
    assert(frames[0].1@ == seq![b'w'] && frames[1].1@ == seq![b't'] && frames[2].1@ == seq![b'b']); // checks worktree_digest_inputs_rule with worktree_recovery_identity_client::check_worktree_digest_inputs in worktree::worktree_recovery_matches_exact_path_and_receipt
    assert(tag@ == "chrono.worktree.add.v1\0".spec_bytes());
}

} // verus!
