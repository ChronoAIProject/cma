use cma_core_store::{
    agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances,
    agent_log_segments::writer_projection::rows::compare_key_bytes,
};
use vstd::prelude::*;

verus! {

fn cursor_advances_only_in_strict_order() {
    let a = [97u8];
    let aa = [97u8, 97u8];
    let b = [98u8];
    let first = recovery_lineage_cursor_advances(None, &a);
    let equal = recovery_lineage_cursor_advances(Some(&aa), &aa);
    let next = recovery_lineage_cursor_advances(Some(&a), &aa);
    let reverse = recovery_lineage_cursor_advances(Some(&b), &aa);
    let prefix_order = compare_key_bytes(&a, &aa);
    let reverse_order = compare_key_bytes(&b, &aa);
    let equal_order = compare_key_bytes(&aa, &aa);
    assert(prefix_order is Less && reverse_order is Greater && equal_order is Equal);
    assert(first && !equal && next && !reverse); // checks recovery_lineage_cursor_rule with capacity_lineage_cursor_client::cursor_advances_only_in_strict_order in recovery_lineage_cursor::cursor_matches_rust_string_order
}

}
