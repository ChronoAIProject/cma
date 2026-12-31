verus! {

pub open spec fn workspace_victim_fields(key_count: Option<usize>, fields: Option<VictimFields>) -> bool {
    match fields {
        Some(selected) => key_count == Some(2usize)
            && selected.agents@ == "agents"@ && selected.worktrees@ == "worktrees"@,
        None => key_count != Some(2usize),
    }
}

pub open spec fn workspace_victim_decoding<A, W>(
    agents: Option<A>, worktrees: Option<W>, decoded: Option<(A, W)>,
) -> bool {
    decoded == (match (agents, worktrees) { (Some(agents), Some(rows)) => Some((agents, rows)), _ => None })
}

pub open spec fn workspace_origin_field(field: &str) -> bool {
    field@ == "admitted_fence"@
}

pub open spec fn workspace_origin_presence(document: Option<bool>, present: bool) -> bool {
    present == !(document matches Some(false))
}

pub open spec fn workspace_cursor_filter(ready_at: &str, workspace: &str, plan: WorkspaceCursor) -> bool {
    plan.conjunction@ == "$and"@ && plan.alternatives@ == "$or"@
        && plan.ready_field@ == "work_ready_at"@ && plan.id_field@ == "_id"@
        && plan.later@ == "$gt"@ && plan.ready_at@ == ready_at@ && plan.workspace@ == workspace@
}

pub open spec fn workspace_parent_read(parent: &str, shard: u16, owner: &str, plan: ParentRead) -> bool {
    plan.id.0@ == "_id"@ && plan.id.1@ == parent@
        && plan.shard.0@ == "shard_id"@ && plan.shard.1 == shard as i32
        && plan.owner.0@ == "owner"@ && plan.owner.1@ == owner@
        && plan.maintenance.0@ == "ledger_maintenance"@
        && plan.maintenance.1@ == "$exists"@ && !plan.maintenance.2
}

pub open spec fn workspace_parent_lock(read: ParentRead, revision: i64, plan: ParentLock) -> bool {
    plan.read == read
        && plan.revision.0@ == "revision"@ && plan.revision.1 == revision
        && plan.shard_expression@ == "$expr"@ && plan.exact@ == "$eq"@
        && plan.stored_shard@ == "$shard_id"@ && plan.conjunction@ == "$and"@
        && plan.update@ == "$inc"@ && plan.fence.0@ == "runtime_writer_claim_fence"@ && plan.fence.1 == 1
}

pub open spec fn workspace_claim_error<E>(transient: bool, reported: E, result: Result<(), E>) -> bool {
    result == (if transient { Ok(()) } else { Err(reported) })
}

pub open spec fn workspace_claim_path(status: WorkspaceStatus, path: ClaimPath) -> bool {
    (path is Creation) == (status is Preparing)
}

pub open spec fn workspace_preparing_probe_input(
    operation: bool, resolved: bool, recovery: bool, attempts: u32, fence: u64,
    binding: Option<bool>, input: WorkspaceProbe,
) -> bool {
    input.preparing && input.operation_present == operation
        && input.resolved_commit_present == resolved
        && input.prepare_recovery_present == recovery && input.attempts == attempts
        && (input.custody matches ProbeCustody::Mongo { staged_work_fence, binding_matches }
            && staged_work_fence == fence && binding_matches == binding)
}

pub open spec fn workspace_claim_input<T>(observed: Option<T>, result: Result<T, ()>) -> bool {
    result == (match observed { Some(value) => Ok(value), None => Err(()) })
}

}
