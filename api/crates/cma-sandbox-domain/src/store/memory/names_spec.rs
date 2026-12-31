verus! {

pub open spec fn store_parent_rule(stored: &str, requested: &str, result: bool) -> bool {
    result == (stored@ == requested@)
}

pub open spec fn store_page_key_rule(stored: &str, requested: &str, id: &str, result: Option<&str>) -> bool {
    &&& (result is None <==> stored@ != requested@)
    &&& (result is Some ==> result->0@ == id@)
}

pub open spec fn stored_workspace_name_rule(
    parent: &str, name: &str, requested_parent: &str, requested_name: &str, removed: bool, result: bool,
) -> bool {
    result == (!removed && (parent@, name@) == (requested_parent@, requested_name@))
}

pub open spec fn stored_worktree_name_rule(
    parent: &str, name: &str, requested_parent: &str, requested_name: &str, result: bool,
) -> bool {
    result == ((parent@, name@) == (requested_parent@, requested_name@))
}

}
