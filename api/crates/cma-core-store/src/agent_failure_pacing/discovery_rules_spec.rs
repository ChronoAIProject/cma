use cma_sandbox_domain::placement::observed_scope_result;

verus! {

pub open spec fn startup_page_rule(
    limit: u16, maximum: u16, cursor_accepted: Option<bool>, result: bool,
) -> bool {
    result <==> 1 <= limit <= maximum && (cursor_accepted matches Some(accepted) ==> accepted)
}

// The scan holds the shard of the row's own Sandbox under its current placement. A UTC time ends in a literal Z.
pub open spec fn startup_row_rule(scope: &WorkScope, row: &StartupRow, result: bool) -> bool {
    result <==> {
        &&& row.id@.len() > 0 && row.ready_at@.len() > 0 && row.ready_at@.last() == 90
        &&& observed_scope_result(scope, scope.placement_revision, row.sandbox_shard, row.sandbox_shard, true)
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
