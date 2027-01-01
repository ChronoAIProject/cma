verus! {

pub open spec fn admission_parent_guard_rule(id: &str, schema: i64, revision: i64, parent: AdmissionParent, guard: &ParentGuard<'_>) -> bool {
    &&& guard.id@ == id@ && guard.schema == schema && guard.revision == revision
    &&& guard.cleanup_fields@[0]@ == "channel_reuse_cleanup_execution"@
    &&& guard.cleanup_fields@[1]@ == "owned_workspace_cleanup_admission_v1"@
    &&& match parent {
        AdmissionParent::Workspace(number) => guard.worktree == Some(number) && !guard.retirement_absent,
        AdmissionParent::Sandbox => guard.worktree is None && guard.retirement_absent,
    }
}

}
