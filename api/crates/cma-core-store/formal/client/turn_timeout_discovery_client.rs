use cma_core_store::turn_timeout_discovery::rules::{due_candidate, due_page};
use vstd::prelude::*;

verus! {

fn due_page_keeps_exact_cursor(now: i64, marker: Option<(i64, &str)>) {
    let result = due_page(true, now, marker);
    let closed = due_page(false, now, marker);
    let tail = due_page(true, 42, Some((41, "agt-a")));
    let first = due_page(true, 42, None);
    let ghost ties = tail matches Some(ref page) && (page.after matches Some((41, id)) && id@ == "agt-a"@);
    let ghost query_bounds = first matches Some(ref page) && page.cutoff_ms == 42 && page.after is None && page.rows == 32 && page.query_seconds == 1;
    let ghost exact = result matches Some(ref page) && page.cutoff_ms == now && page.after == marker;
    let ghost operators = result matches Some(ref page) && page.continuation_operator@ == "$gt"@ && page.due_operator@ == "$lte"@ && page.alternatives_operator@ == "$or"@;
    let ghost indexed = result matches Some(ref page)
        && page.id_field@ == "_id"@ && page.state@ == "armed"@ && page.index@ == "agents_turn_policy_due"@
        && page.state_field@ == "record.conversation.turn_timeout.disposition.state"@
        && page.deadline_field@ == "record.conversation.turn_timeout.deadline_at_ms"@;
    assert(exact && ties && query_bounds && operators && indexed && closed is None); // checks due_turn_page_rule with turn_timeout_discovery_client::due_page_keeps_exact_cursor in turn_timeout_discovery::due_query_preserves_floor_index_and_cursor
}

fn due_candidate_requires_both_fields(id: &str, deadline: i64) {
    let present = due_candidate(Some(id), Some(deadline));
    let missing_id = due_candidate(None, Some(-1));
    let missing_time = due_candidate(Some("agt-a"), None);
    let signed = due_candidate(Some("agt-a"), Some(-1));
    let ghost exact = present matches Some((agent, time)) && agent@ == id@ && time == deadline;
    let ghost keeps_signed = signed matches Some((agent, -1)) && agent@ == "agt-a"@;
    assert(exact && keeps_signed && missing_id is None && missing_time is None); // checks due_turn_candidate_rule with turn_timeout_discovery_client::due_candidate_requires_both_fields in turn_timeout_discovery::due_row_requires_original_agent_and_bson_int64
}

}
