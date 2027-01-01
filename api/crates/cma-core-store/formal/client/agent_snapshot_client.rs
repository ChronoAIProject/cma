use cma_core_store::agent_log_segments::snapshot::rules::*;
use vstd::prelude::*;

verus! {

pub fn exact_snapshot_find(collection: &str, id: &str, budget: u8) {
    let with_budget = snapshot_find(collection, id, Some(budget));
    let plain = snapshot_find::<u8>("agents", "agent-a", None);
    assert(with_budget.collection@ == collection@ && with_budget.identity.0@ == "_id"@ && with_budget.identity.1@ == id@ && with_budget.limit == 1 && with_budget.single_batch && (with_budget.projection matches Some((key, value)) && key@ == "projection"@ && value == budget) && plain.collection@ == "agents"@ && plain.identity.1@ == "agent-a"@ && plain.limit == 1 && plain.single_batch && plain.projection is None); // checks agent_snapshot_find_rule with agent_snapshot_client::exact_snapshot_find in agent_log_strand_c::snapshot_requires_exact_server_time_and_one_closed_row
}

pub fn snapshot_requires_both_time_components_and_closed_cursor(
    session: Option<(u32, u32)>, observed: (u32, u32), id: Option<i64>,
) {
    let actual = snapshot_cursor(session, observed, id);
    let exact = snapshot_cursor(Some((7, 12)), (7, 12), Some(0));
    let wrong_increment = snapshot_cursor(Some((7, 11)), (7, 12), Some(0));
    let wrong_time = snapshot_cursor(Some((6, 12)), (7, 12), Some(0));
    let open = snapshot_cursor(Some((7, 12)), (7, 12), Some(1));
    let missing = snapshot_cursor(None, (7, 12), Some(0));
    let missing_id = snapshot_cursor(Some((7, 12)), (7, 12), None);
    assert(actual == (session == Some(observed) && id == Some(0)) && exact && !wrong_increment && !wrong_time && !open && !missing && !missing_id); // checks agent_snapshot_cursor_rule with agent_snapshot_client::snapshot_requires_both_time_components_and_closed_cursor in agent_log_strand_c::snapshot_requires_exact_server_time_and_one_closed_row
}

pub fn one_original_snapshot_row(rows: &[u8]) {
    let selected = snapshot_row(rows);
    let empty = snapshot_row::<u8>(&[]);
    let one = snapshot_row(&[9u8]);
    let two = snapshot_row(&[9u8, 8u8]);
    assert((selected is Some) == (rows.len() == 1) && (selected matches Some(value) ==> *value == rows[0]) && empty is None && (one matches Some(value) && *value == 9) && two is None); // checks agent_snapshot_row_rule with agent_snapshot_client::one_original_snapshot_row in agent_log_strand_c::snapshot_requires_exact_server_time_and_one_closed_row
}

}
