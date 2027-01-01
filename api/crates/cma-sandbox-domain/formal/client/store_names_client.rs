use cma_sandbox_domain::store::{
    store_page_key, store_parent_matches, workspace_name_occupied, worktree_name_occupied,
};
use vstd::prelude::*;

verus! {

pub fn check_store_parent(stored: &str, requested: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let same = store_parent_matches("a", "a");
    let other = store_parent_matches("a", "b");
    assert(same && !other); // checks store_parent_rule with store_names_client::check_store_parent in store_cases::store_name_scope_and_retirement_boundaries
    let result = store_parent_matches(stored, requested);
    assert(!result <==> stored@ != requested@);
}

pub fn check_page_key(stored: &str, requested: &str, id: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let selected = store_page_key("a", "a", "b");
    let outside = store_page_key("a", "b", "b");
    assert(selected is Some && selected->0@ == "b"@ && outside is None); // checks store_page_key_rule with store_names_client::check_page_key in store_cases::store_name_scope_and_retirement_boundaries
    let result = store_page_key(stored, requested, id);
    assert(result is Some <==> stored@ == requested@);
    assert(result is Some ==> result->0@ == id@);
}

pub fn check_workspace_name(
    parent: &str, name: &str, requested_parent: &str, requested_name: &str, removed: bool,
) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let occupied = workspace_name_occupied("a", "b", "a", "b", false);
    let released = workspace_name_occupied("a", "b", "a", "b", true);
    assert(occupied && !released); // checks stored_workspace_name_rule with store_names_client::check_workspace_name in store_cases::store_name_scope_and_retirement_boundaries
    let other = workspace_name_occupied("a", "b", "b", "b", false);
    assert(!other);
    let result = workspace_name_occupied(parent, name, requested_parent, requested_name, removed);
    assert(result <==> parent@ == requested_parent@ && name@ == requested_name@ && !removed);
}

pub fn check_worktree_name(parent: &str, name: &str, requested_parent: &str, requested_name: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let occupied = worktree_name_occupied("a", "b", "a", "b");
    let other = worktree_name_occupied("a", "b", "b", "b");
    assert(occupied && !other); // checks stored_worktree_name_rule with store_names_client::check_worktree_name in store_cases::store_name_scope_and_retirement_boundaries
    let different = worktree_name_occupied("a", "b", "a", "a");
    assert(!different);
    let result = worktree_name_occupied(parent, name, requested_parent, requested_name);
    assert(!result <==> parent@ != requested_parent@ || name@ != requested_name@);
}

}
