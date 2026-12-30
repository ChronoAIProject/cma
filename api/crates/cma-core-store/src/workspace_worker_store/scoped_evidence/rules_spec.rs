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

}
