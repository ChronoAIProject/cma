verus! {

pub open spec fn backfill_minute_choice_rule(
    cursor: u64, due: Option<u64>, retry_turn: Option<bool>, last_end: u64,
    result: (u64, bool),
) -> bool {
    let cursor_end = cursor as int + 60;
    let prefer_due = retry_turn == Some(true) || (last_end < u64::MAX && (last_end as int) < cursor_end);
    &&& result.1 == (due.is_some() && prefer_due)
    &&& (result.1 ==> due == Some(result.0))
    &&& (!result.1 ==> result.0 == cursor)
}

pub open spec fn backfill_progress_rule(
    cursor: u64, minute_end: u64, retrying: bool, result: (u64, bool),
) -> bool {
    &&& result.1 == !retrying
    &&& (retrying ==> result.0 == cursor)
    &&& (!retrying ==> result.0 == minute_end)
}


pub open spec fn backfill_cursor_rule(
    stored: Option<Option<i64>>, capture_start: u64, result: Option<u64>,
) -> bool {
    match stored {
        None => result matches Some(minute) && minute as int == (capture_start as int / 60) * 60,
        Some(Some(value)) if value >= 0 => result matches Some(minute) && minute as int == value as int,
        Some(_) => result.is_none(),
    }
}

pub open spec fn backfill_scope_start_rule(
    minute: u64, capture_start: u64, scope_end: u64, lifecycle_complete: bool, result: (u64, bool),
) -> bool {
    let (start, held) = result;
    &&& start >= minute && start >= capture_start
    &&& start == minute || start == capture_start
    &&& held == (!(start < scope_end) || (start != minute && !lifecycle_complete))
}


pub open spec fn backfill_fence_coordinates_rule(
    enabled: bool, source: u64, projected: Option<u64>, sequence: u64,
    result: Result<Option<BackfillFenceCoordinates>, ()>,
) -> bool {
    let overflow = source > i64::MAX as u64 || sequence > i64::MAX as u64
        || (projected matches Some(old) && old > i64::MAX as u64);
    match result {
        Ok(None) => !enabled,
        Err(()) => enabled && overflow,
        Ok(Some(plan)) => enabled && !overflow && plan.source_revision as int == source as int
            && plan.sequence as int == sequence as int
            && (projected.is_none() ==> plan.projected_revision.is_none())
            && (projected matches Some(old) ==> plan.projected_revision matches Some(current)
                && current as int == old as int),
    }
}

pub open spec fn backfill_source_page_rule(
    enabled: bool, namespace: &str, after: &str, result: Option<(&str, &str, i64)>,
) -> bool {
    result.is_some() == enabled
        && (result matches Some((scope, cursor, bound)) ==> scope@ == namespace@
            && cursor@ == after@ && bound == 32)
}

pub open spec fn backfill_prefix_successor_rule(revision: u64, latest: u64, result: Option<u64>) -> bool {
    match result {
        None => revision >= latest,
        Some(next) => revision < latest && next as int == revision as int + 1,
    }
}

pub open spec fn backfill_pending_link_rule(prior: Option<u64>, revision: u64, result: bool) -> bool {
    result == (prior == Some(revision))
}

pub open spec fn backfill_previous_part_rule(first: u64, result: Option<u64>) -> bool {
    match result {
        None => first < 3,
        Some(previous) => previous >= 2 && previous as int + 1 == first as int,
    }
}


pub open spec fn backfill_run_rule(enabled: bool, stream: &str, result: Option<&str>) -> bool {
    result.is_some() == enabled && (result matches Some(id) ==> id@ == stream@)
}

pub open spec fn backfill_overlap_read_rule(
    caught_up: bool, revision: u64, scope_end: u64, result: Option<(u64, u64)>,
) -> bool {
    result.is_none() == caught_up && (result matches Some((prior, end)) ==> prior == revision && end == scope_end)
}


pub open spec fn backfill_prefix_allowed_rule<T>(overlapping: &Option<T>, result: bool) -> bool {
    result == (overlapping matches None)
}

}
