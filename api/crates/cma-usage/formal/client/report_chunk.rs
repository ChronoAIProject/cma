use cma_usage::{report_chunk_add, report_chunk_plan, ChunkChildren};
use vstd::prelude::*;

verus! {

fn check_report_chunk_add() {
    let accepted = report_chunk_add(i64::MAX - 3, 3);
    assert(accepted == Some(i64::MAX)); // checks report_chunk_add_rule as export_report_chunk_add with check_report_chunk_add in report_chunk::report_chunk_preserves_fence_and_order
    let overflow = report_chunk_add(i64::MAX - 3, 4);
    let underflow = report_chunk_add(i64::MIN, -1);
    assert(overflow.is_none() && underflow.is_none());
}

fn check_report_chunk_plan() {
    let exact = report_chunk_plan(30, 30, 1, 2);
    assert(exact matches Some(plan) && plan.remaining_bytes == 0); // checks report_chunk_plan_rule as export_report_chunk_plan with check_report_chunk_plan in report_chunk::report_chunk_preserves_fence_and_order
    assert(exact matches Some(plan) && plan.bytes == 30 && plan.rows == 1 && plan.charts == 2
        && plan.children@[0] == Some(ChunkChildren::Rows) && plan.children@[1] == Some(ChunkChildren::Charts));
    let chart_only = report_chunk_plan(18, 30, 0, 1);
    assert(chart_only matches Some(plan) && plan.remaining_bytes == 12
        && plan.children@[0].is_none() && plan.children@[1] == Some(ChunkChildren::Charts));
    let overflow = report_chunk_plan(31, 30, 1, 2);
    assert(overflow.is_none());
}

}
