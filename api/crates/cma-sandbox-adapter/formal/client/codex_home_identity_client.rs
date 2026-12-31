use cma_sandbox_adapter::codex_home_identity::{codex_home_component, codex_skill_digest, codex_worktree_shape};
use vstd::prelude::*;

verus! {

pub fn check_codex_home_component(bytes: &[u8]) {
    let allowed = codex_home_component(bytes);
    let ghost forbidden = exists |i: int| 0 <= i < bytes@.len()
        && !(48 <= #[trigger] bytes@[i] <= 57 || 65 <= bytes@[i] <= 90 || 97 <= bytes@[i] <= 122
            || bytes@[i] == 45 || bytes@[i] == 95);
    assert(!allowed == (bytes@.len() == 0 || forbidden)); // checks codex_home_component_rule with check_codex_home_component in codex_home_plan_boundaries
    let valid = codex_home_component(&[b'A', b'_', b'7', b'-']);
    let nested = codex_home_component(&[b'a', b'/']);
    let empty = codex_home_component(&[]);
    assert(valid && !nested && !empty);
}

pub fn check_codex_skill_digest(bytes: &[u8]) {
    let allowed = codex_skill_digest(bytes);
    let ghost forbidden = exists |i: int| 0 <= i < bytes@.len()
        && !(48 <= #[trigger] bytes@[i] <= 57 || 65 <= bytes@[i] <= 70 || 97 <= bytes@[i] <= 102);
    assert(!allowed == (bytes@.len() != 64 || forbidden)); // checks codex_skill_digest_rule with check_codex_skill_digest in codex_home_plan_boundaries
    let uppercase = [b'F'; 64];
    let too_short = [b'0'; 63];
    let wrong_byte = [b'G'; 64];
    assert(uppercase@ =~= Seq::new(64, |i: int| 70u8));
    assert(too_short@.len() == 63);
    assert(wrong_byte@[0] == 71);
    let upper = codex_skill_digest(&uppercase);
    let short = codex_skill_digest(&too_short);
    let invalid = codex_skill_digest(&wrong_byte);
    assert(upper && !short && !invalid);
}

pub fn check_codex_worktree_shape(parts: &[&str]) {
    let allowed = codex_worktree_shape(parts);
    proof { reveal_strlit(""); }
    let ghost workspace = parts@[3]@;
    let ghost name = parts@[5]@;
    let ghost names = parts@.len() == 6
        && workspace != ""@ && workspace != "."@ && workspace != ".."@
        && name != ""@ && name != "."@ && name != ".."@;
    let ghost layout = names && parts@[0]@ == ""@ && parts@[1]@ == "home"@
        && parts@[2]@ == "cma"@ && parts@[4]@ == ".worktrees"@;
    assert(allowed == layout) by { // checks codex_worktree_shape_rule with check_codex_worktree_shape in codex_home_plan_boundaries
        if layout {
            assert(workspace.len() > 0 && name.len() > 0) by {
                if workspace.len() == 0 {
                    assert(workspace =~= ""@);
                }
                if name.len() == 0 {
                    assert(name =~= ""@);
                }
            };
        }
    };
    proof {
        reveal_strlit("");
        reveal_strlit("repo");
        reveal_strlit("wt-7");
        reveal_strlit(".");
        reveal_strlit("..");
        assert(""@.len() == 0 && "repo"@.len() == 4 && "wt-7"@.len() == 4);
        assert("."@.len() == 1 && ".."@.len() == 2);
    }
    let valid = codex_worktree_shape(&["", "home", "cma", "repo", ".worktrees", "wt-7"]);
    let parent = codex_worktree_shape(&["", "home", "cma", "repo", ".worktrees", ".."]);
    assert(valid && !parent);
}

}
