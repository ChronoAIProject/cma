verus! {

pub open spec fn ledger_query_has_keys(
    query: LedgerQuery<'_>,
    collection: &str,
    identity_key: &str,
    identity: &str,
    name: Option<(&str, &str)>,
    index_suffix: Option<&str>,
) -> bool {
    &&& query.collection@ == collection@
    &&& query.id.key@ == identity_key@
    &&& query.id.value@ == identity@
    &&& match (query.name, name) {
        (None, None) => true,
        (Some(field), Some((key, value))) => field.key@ == key@ && field.value@ == value@,
        _ => false,
    }
    &&& match (query.index_suffix, index_suffix) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual@ == expected@,
        _ => false,
    }
    &&& query.sort_key@ == "_id"@
    &&& query.ascending == 1
}

pub open spec fn ledger_lookup_rule(lookup: LedgerLookup<'_>, plan: LedgerReadPlan<'_>) -> bool {
    match lookup {
        LedgerLookup::Id { collection, id } =>
            ledger_query_has_keys(plan.current, collection, "_id", id, None, None)
                && plan.legacy is None,
        LedgerLookup::Workspace { sandbox, name } =>
            ledger_query_has_keys(plan.current, "workspaces", "sandbox_id", sandbox, Some(("name", name)), Some("_id"))
                && match plan.legacy {
                    Some(query) => ledger_query_has_keys(query, "workspaces", "record.sandbox_id", sandbox, Some(("record.name", name)), Some("_id")),
                    None => false,
                },
        LedgerLookup::Worktree { workspace, name } =>
            ledger_query_has_keys(plan.current, "worktrees", "workspace_id", workspace, Some(("name", name)), None)
                && match plan.legacy {
                    Some(query) => ledger_query_has_keys(query, "worktrees", "record.workspace_id", workspace, Some(("record.name", name)), Some("_id")),
                    None => false,
                },
        LedgerLookup::Agents { worktree } =>
            ledger_query_has_keys(plan.current, "agents", "worktree_id", worktree, None, Some("_id"))
                && match plan.legacy {
                    Some(query) => ledger_query_has_keys(query, "agents", "record.worktree_id", worktree, None, Some("_id")),
                    None => false,
                },
    }
}

pub open spec fn ledger_cursor_rule(read: usize, capacity: u32, plan: Option<LedgerCursorPlan>) -> bool {
    match plan {
        Some(plan) => read as int <= capacity as int && plan.limit as int == capacity as int - read as int + 1 && plan.max_seconds == 2,
        None => read as int > capacity as int,
    }
}

pub open spec fn ledger_dependency_rule(read: usize, capacity: u32, next: Option<usize>) -> bool {
    match next {
        Some(next) => (read as int) < capacity as int && next as int == read as int + 1,
        None => read as int >= capacity as int,
    }
}

pub open spec fn ledger_byte_charge_rule(previous: usize, size: usize, limit: usize, charge: LedgerByteCharge) -> bool {
    let total = previous as int + size as int;
    match charge {
        LedgerByteCharge::Overflow => total > usize::MAX,
        LedgerByteCharge::OverLimit(bytes) => limit < total && total <= usize::MAX && bytes == total,
        LedgerByteCharge::Charged(bytes) => total <= limit && bytes == total,
    }
}

pub open spec fn ledger_selection_rule<Row>(first: Option<Row>, conflict: Option<Row>, row: Option<Row>) -> bool {
    match row {
        Some(value) => first == Some(value) && conflict is None,
        None => first is None || conflict is Some,
    }
}

pub open spec fn ledger_digest_start_rule(fingerprint: &[u8], inputs: [&[u8]; 2]) -> bool {
    &&& inputs[0]@ == b"chrono.runtime.ledger.collection.authority.v1\0"@
    &&& inputs[1]@ == fingerprint@
}

pub open spec fn ledger_digest_frame_rule(context: &[u8], bson: &[u8], frame: [(u64, &[u8]); 2]) -> bool {
    &&& frame[0].0 == context@.len()
    &&& frame[0].1@ == context@
    &&& frame[1].0 == bson@.len()
    &&& frame[1].1@ == bson@
}

pub open spec fn ledger_read_result_rule<T>(digest: T, rows: usize, bytes: usize, result: (T, u64, u64)) -> bool {
    &&& result.0 == digest
    &&& result.1 as int == rows as int
    &&& result.2 as int == bytes as int
}

} // verus!
