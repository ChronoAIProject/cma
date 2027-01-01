verus! {

pub open spec fn agent_snapshot_find_rule<T>(
    collection: &str, agent_id: &str, budget: Option<T>, plan: SnapshotFind<T>,
) -> bool {
    &&& plan.collection@ == collection@
    &&& plan.identity.0@ == "_id"@ && plan.identity.1@ == agent_id@
    &&& plan.limit == 1 && plan.single_batch
    &&& match budget {
        None => plan.projection is None,
        Some(budget) => plan.projection matches Some((key, value)) && key@ == "projection"@ && value == budget,
    }
}

pub open spec fn agent_snapshot_cursor_rule(
    session: Option<(u32, u32)>, observed: (u32, u32), cursor_id: Option<i64>, valid: bool,
) -> bool {
    valid == (session == Some(observed) && cursor_id == Some(0))
}

pub open spec fn agent_snapshot_row_rule<T>(rows: &[T], row: Option<&T>) -> bool {
    (row is Some) == (rows.len() == 1)
        && (row matches Some(row) ==> *row == rows[0])
}

}
