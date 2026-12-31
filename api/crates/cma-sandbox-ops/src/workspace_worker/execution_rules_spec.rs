verus! {

pub open spec fn scoped_workspace_claim_rule(requested: (&str, &str), claimed: (&str, &str), holder: Option<&str>, scoped_holder: &str, result: bool) -> bool {
    result == (holder.is_some() &&
        (claimed.0@, claimed.1@, holder.unwrap()@) == (requested.0@, requested.1@, scoped_holder@))
}

pub open spec fn scoped_workspace_member_rule(claimed_by: &str, current_member: &str, result: bool) -> bool {
    result == (current_member@ == claimed_by@)
}

pub open spec fn workspace_execution_pin_rule(already_pinned: bool, current_revision: u64, result: WorkspaceExecutionPin) -> bool {
    match result {
        WorkspaceExecutionPin::Retain => already_pinned,
        WorkspaceExecutionPin::Save(next) => !already_pinned && next as int == current_revision as int + 1,
        WorkspaceExecutionPin::Overflow => !already_pinned && current_revision == u64::MAX,
    }
}

}
