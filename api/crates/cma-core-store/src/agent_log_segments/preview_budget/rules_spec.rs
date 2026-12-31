verus! {

pub open spec fn preview_catalog_charge_rule(
    used: usize, limit: usize, bytes: usize, result: (usize, bool),
) -> bool {
    let sum = used as int + bytes as int;
    &&& result.0 as int == if sum > usize::MAX { usize::MAX as int } else { sum }
    &&& result.1 == (sum <= limit || limit == usize::MAX)
}

pub open spec fn preview_source_charge_rule(
    reads: usize, charged: usize, remaining: usize, bytes: usize,
    result: (Option<usize>, usize, Option<usize>),
) -> bool {
    let sum = charged as int + bytes as int;
    &&& match result.0 {
        Some(next) => next as int == reads as int + 1,
        None => reads == usize::MAX,
    }
    &&& result.1 as int == if sum > usize::MAX { usize::MAX as int } else { sum }
    &&& match result.2 {
        Some(left) => left as int + bytes == remaining,
        None => remaining < bytes,
    }
}

pub open spec fn preview_payload_size_rule(remaining: usize, bytes: i64) -> bool {
    0 <= bytes && (bytes == 0 || bytes as int + 128 <= remaining)
}

pub open spec fn preview_row_step_rule(remaining: usize, found: bool) -> usize {
    if found { (remaining as int - 1) as usize } else { 0 }
}


pub open spec fn preview_query_plan_rule(kind: &QueryKind, plan: &QueryPlan) -> bool {
    &&& plan.offset == match kind { QueryKind::CallerOffset(value) => *value, _ => 0 }
    &&& match plan.sort_override {
        Some((field, direction)) => kind is PreviousSequence && (field@, direction) == ("seq"@, -1i32),
        None => !(kind is PreviousSequence),
    }
    &&& match plan.hint_name {
        Some(hint) => kind is PreviousSequence && hint@ == "agent_log_sequence"@,
        None => !(kind is PreviousSequence),
    }
}

pub open spec fn preview_scan_plan_rule(remaining: usize, after: Option<i64>, plan: ScanPlan) -> bool {
    &&& (plan is Complete) == (remaining == 0)
    &&& (plan is First) == (remaining > 0 && after.is_none())
    &&& match plan {
        ScanPlan::First { sort } => (sort.0@, sort.1) == ("seq"@, 1i32),
        ScanPlan::StrictlyAfter { field, operator, cursor, sort } => {
            &&& (sort.0@, sort.1) == ("seq"@, 1i32)
            &&& (field@, operator@) == ("seq"@, "$gt"@)
            &&& after == Some(cursor)
            &&& remaining > 0
        },
        _ => true,
    }
}

pub open spec fn preview_raw_read_plan_rule(raw_bytes: Option<usize>, result: usize) -> bool {
    (raw_bytes.is_none() && result == 5) || raw_bytes == Some(result)
}

}
