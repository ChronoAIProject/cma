use cma_core_store::agent_log_storage::publication_read_plan::{
    active_tail, captured_point, publication, tail_filter,
};
use vstd::prelude::*;

verus! {

pub fn current_publication_uses_descending_two_row_witness(id: &str, incarnation: &str, index: &str) {
    let plan = publication(id, incarnation, 17, index);
    let ghost exact = plan.identity.0@ == "agent_id"@ && plan.identity.1@ == id@
        && plan.incarnation.0@ == "incarnation"@ && plan.incarnation.1@ == incarnation@
        && plan.revision.0@ == "head_revision"@ && plan.revision.1@ == "$lte"@
        && plan.revision.2 == 17 && plan.direction == -1 && plan.index@ == index@
        && plan.limit == -2 && plan.batch == 2 && plan.timeout_ms == 1000;
    assert(exact); // checks agent_log_publication_read with publication_read_plan_client::current_publication_uses_descending_two_row_witness in agent_log_strand_c::publication_and_tail_queries_preserve_the_original_ranges
}

pub fn tail_filter_preserves_both_inclusive_boundaries(id: &str) {
    let filter = tail_filter(id, 7, 7);
    let ghost exact = filter.identity.0@ == "agent_id"@ && filter.identity.1@ == id@
        && filter.sequence@ == "seq"@ && filter.lower.0@ == "$gte"@
        && filter.lower.1 == 7 && filter.upper.0@ == "$lte"@ && filter.upper.1 == 7;
    assert(exact); // checks agent_log_active_tail_range with publication_read_plan_client::tail_filter_preserves_both_inclusive_boundaries in agent_log_strand_c::publication_and_tail_queries_preserve_the_original_ranges
}

pub fn active_tail_keeps_limit_order_batch_and_snapshot(id: &str, limit: i64) {
    let active = active_tail(id, 7, 13, limit, true);
    let current = active_tail("agent-a", 1, 2, 3, false);
    let ghost exact = active.filter.identity.0@ == "agent_id"@ && active.filter.identity.1@ == id@
        && active.filter.sequence@ == "seq"@ && active.filter.lower.0@ == "$gte"@
        && active.filter.lower.1 == 7 && active.filter.upper.1 == 13
        && active.order == 1 && active.limit == limit && active.batch == 64 && active.snapshot
        && !current.snapshot && current.limit == 3;
    assert(exact); // checks agent_log_active_tail_read with publication_read_plan_client::active_tail_keeps_limit_order_batch_and_snapshot in agent_log_strand_c::publication_and_tail_queries_preserve_the_original_ranges
}

pub fn captured_point_matches_exact_agent_and_sequence(id: &str) {
    let captured = captured_point(id, 19, true);
    let current = captured_point("agent-a", 0, false);
    let ghost exact = captured.identity.0@ == "agent_id"@ && captured.identity.1@ == id@
        && captured.sequence.0@ == "seq"@ && captured.sequence.1 == 19 && captured.snapshot
        && current.sequence.1 == 0 && !current.snapshot;
    assert(exact); // checks agent_log_captured_point_read with publication_read_plan_client::captured_point_matches_exact_agent_and_sequence in agent_log_strand_c::publication_and_tail_queries_preserve_the_original_ranges
}

}
