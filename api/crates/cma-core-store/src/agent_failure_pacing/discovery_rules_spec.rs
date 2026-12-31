verus! {

pub open spec fn startup_page_rule(
    limit: u16, maximum: u16, cursor_accepted: Option<bool>, result: bool,
) -> bool {
    result <==> 1 <= limit <= maximum && (cursor_accepted matches Some(accepted) ==> accepted)
}

pub open spec fn startup_row_rule(row: &StartupRow, result: bool) -> bool {
    result <==> {
        &&& row.named && row.utc && row.scanned
        &&& row.ready_ms matches Some(ready_ms) && ready_ms >= 0
        &&& row.stored_shard matches Some(shard) && shard as int == row.sandbox_shard as int
    }
}

pub open spec fn discovery_index_rule(ordinary: bool, paced: bool, result: Option<WorkIndex>) -> bool {
    match result {
        Some(WorkIndex::Due) => ordinary,
        Some(WorkIndex::Paced) => paced && !ordinary,
        None => !ordinary && !paced,
    }
}

}
