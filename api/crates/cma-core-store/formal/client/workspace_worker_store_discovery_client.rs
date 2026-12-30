use cma_core_store::workspace_worker_store::discovery_rules::{
    fills_workspace_page, valid_page_limit,
};
use vstd::prelude::*;

verus! {

pub fn ordinary_and_scoped_reads_require_a_positive_bounded_limit(limit: u16, maximum: u16) {
    let zero = valid_page_limit(0, 200);
    let first = valid_page_limit(1, 200);
    let last = valid_page_limit(200, 200);
    let above = valid_page_limit(201, 200);
    assert(!zero && first && last && !above); // checks workspace_page_limit_rule with workspace_worker_store_discovery_client::ordinary_and_scoped_reads_require_a_positive_bounded_limit in workspace_worker_store::workspace_due_page_keeps_the_filter_and_cursor_bounds
    let valid = valid_page_limit(limit, maximum);
    assert(valid <==> limit > 0 && limit <= maximum);
}

pub fn the_current_row_supplies_only_a_full_page_cursor(earlier: usize, limit: u16) {
    let first = fills_workspace_page(0, 1);
    let short = fills_workspace_page(198, 200);
    let full = fills_workspace_page(199, 200);
    let excess = fills_workspace_page(200, 200);
    let zero = fills_workspace_page(0, 0);
    assert(first && !short && full && !excess && !zero); // checks workspace_page_continuation_rule with workspace_worker_store_discovery_client::the_current_row_supplies_only_a_full_page_cursor in workspace_worker_store::workspace_due_page_keeps_the_filter_and_cursor_bounds
    let current = fills_workspace_page(earlier, limit);
    assert(current <==> earlier as int + 1 == limit as int);
}

}
