use cma_core_store::agent_log_segments::preview_budget::{
    catalog_charge, permits_payload, query_plan, raw_read_charge, remaining_rows, scan_plan,
    source_charge, QueryKind, ScanPlan,
};
use vstd::prelude::*;

verus! {

pub fn check_catalog_charge(used: usize, limit: usize, bytes: usize) {
    let (charged, admitted) = catalog_charge(used, limit, bytes);
    let ghost exact_charge = charged < usize::MAX ==> charged as int == used as int + bytes;
    assert(exact_charge && admitted == (charged <= limit)); // checks preview_catalog_charge_rule with preview_budget_client::check_catalog_charge in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let exact = catalog_charge(12, 17, 5);
    let over = catalog_charge(12, 16, 5);
    assert(exact == (17, true) && over == (17, false));
}

pub fn check_source_charge(reads: usize, used: usize, remaining: usize, bytes: usize) {
    let (next, charged, left) = source_charge(reads, used, remaining, bytes);
    let ghost expected = if remaining < bytes { None } else { Some((remaining - bytes) as usize) };
    let ghost next_read = if reads == usize::MAX { None } else { Some((reads + 1) as usize) };
    let ghost sum = used as int + bytes;
    let ghost exact_charge = charged <= sum && (charged < usize::MAX ==> charged == sum);
    assert(next == next_read && exact_charge && left == expected); // checks preview_source_charge_rule with preview_budget_client::check_source_charge in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let exact = source_charge(2, 0, 5, 5);
    let over = source_charge(2, 0, 4, 5);
    assert(exact == (Some(3), 5, Some(0)) && over == (Some(3), 5, None));
}

pub fn check_payload_size(remaining: usize, bytes: i64) {
    let actual = permits_payload(remaining, bytes);
    let ghost positive_capacity = if remaining > 128 { remaining as int - 128 } else { 0 };
    assert(actual == (0 <= bytes <= positive_capacity)); // checks preview_payload_size_rule with preview_budget_client::check_payload_size in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let exact = permits_payload(129, 1);
    let over = permits_payload(129, 2);
    assert(exact && !over);
}

pub fn check_row_step(remaining: usize, found: bool)
    requires remaining > 0,
{
    let next = remaining_rows(remaining, found);
    assert((found ==> next as int + 1 == remaining) && (!found ==> next == 0)); // checks preview_row_step_rule with preview_budget_client::check_row_step in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let row = remaining_rows(2, true);
    let end = remaining_rows(2, false);
    assert(row == 1 && end == 0);
}

pub fn check_query_plan(kind: &QueryKind) {
    let result = query_plan(kind);
    let ghost expected = match kind {
        QueryKind::CurrentOrder => (0, None, None),
        QueryKind::CallerOffset(value) => (*value, None, None),
        QueryKind::PreviousSequence => (0, Some(("seq"@, -1i32)), Some("agent_log_sequence"@)),
    };
    let ghost hint = match result.hint_name { Some(value) => Some(value@), None => None };
    let ghost sort = match result.sort_override { Some((field, direction)) => Some((field@, direction)), None => None };
    assert((result.offset, sort, hint) == expected); // checks preview_query_plan_rule with preview_budget_client::check_query_plan in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let caller = query_plan(&QueryKind::CallerOffset(u64::MAX));
    let prior = query_plan(&QueryKind::PreviousSequence);
    assert(caller.offset == u64::MAX && caller.sort_override.is_none() && prior.offset == 0);
    assert(prior.sort_override matches Some((field, -1)) && field@ == "seq"@);
}

pub fn check_scan_plan(remaining: usize, after: Option<i64>) {
    let result = scan_plan(remaining, after);
    let ghost valid = match result {
        ScanPlan::Complete => remaining == 0,
        ScanPlan::First { sort } => remaining > 0 && after.is_none() && sort.0@ == "seq"@ && sort.1 == 1,
        ScanPlan::StrictlyAfter { field, operator, cursor, sort } => {
            remaining > 0 && after == Some(cursor) && (field@, operator@) == ("seq"@, "$gt"@)
                && sort.0@ == "seq"@ && sort.1 == 1
        },
    };
    assert(valid); // checks preview_scan_plan_rule with preview_budget_client::check_scan_plan in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let empty = scan_plan(0, Some(7));
    let resume = scan_plan(1, Some(7));
    assert(empty is Complete);
    assert(resume matches ScanPlan::StrictlyAfter { cursor: 7, .. });
}

pub fn check_raw_charge(raw: Option<usize>) {
    let result = raw_read_charge(raw);
    assert((raw.is_none() ==> result == 5) && (raw.is_some() ==> raw == Some(result))); // checks preview_raw_read_plan_rule with preview_budget_client::check_raw_charge in preview_budget::preview_charge_and_deadline_keep_exact_edges
    let empty = raw_read_charge(None);
    let present = raw_read_charge(Some(31));
    assert(empty == 5 && present == 31);
}

}
