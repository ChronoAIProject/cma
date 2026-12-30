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

}
