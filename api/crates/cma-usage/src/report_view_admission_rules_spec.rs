verus! {

pub open spec fn report_view_pointer_rule(pointer: ViewPointer<'_>, version: i64, expected_kind: &str, principal: &str, admin: bool, accepted: bool) -> bool {
    let has_scope = pointer.principal matches Some(subject) && subject@ == principal@;
    let is_retained = pointer.kind matches Some(kind) && kind@ == expected_kind@;
    accepted <==> has_scope && is_retained && pointer.admin == Some(admin) && pointer.version == Some(version)
}

pub open spec fn report_view_capacity_rule(kind: ViewCapacity, global: u64, tenant: u64, accepted: bool) -> bool {
    let (global_limit, tenant_limit): (int, int) = if kind is Pointers { (64, 8) } else { (512, 64) };
    accepted <==> global < global_limit && tenant < tenant_limit
}

pub open spec fn report_reservation_room_rule(held: i64, cap: i64, requested: i64, accepted: bool) -> bool {
    accepted <==> held as int + requested as int <= cap
}

pub open spec fn report_view_revision_rule(previous: Option<i64>, result: Option<i64>) -> bool {
    match result {
        None => previous == Some(i64::MAX),
        Some(revision) => match previous {
            None => revision == 1,
            Some(previous) => revision as int == previous as int + 1,
        },
    }
}


pub open spec fn active_view_rule(stored: Option<Option<&str>>, result: ActiveView<'_>) -> bool {
    match result {
        ActiveView::NoJob => stored.is_none(),
        ActiveView::Malformed => stored == Some(None),
        ActiveView::Job(id) => stored == Some(Some(id)),
    }
}

pub open spec fn view_expires_rule(at: u64, retained: u64, result: Option<u64>) -> bool {
    let cutoff = at as int + retained as int;
    match result {
        Some(expiry) => expiry as int == cutoff,
        None => cutoff > u64::MAX,
    }
}

pub open spec fn pointer_expires_rule(retained: u64, result: Option<u64>) -> bool {
    let cutoff = retained as int + 86_400;
    match result {
        Some(expiry) => expiry as int == cutoff,
        None => cutoff > u64::MAX,
    }
}

pub open spec fn view_poll_prefix_rule(admin: bool, prefix: &str) -> bool {
    &&& (admin ==> prefix@ == "/api/v1/admin/usage/metrics"@)
    &&& (!admin ==> prefix@ == "/api/v1/usage/metrics"@)
}

pub open spec fn view_queue_room_rule(queued: u64, cap: u64, result: bool) -> bool {
    result <==> queued < cap
}

pub open spec fn view_cutoff_rule(at: u64, delay: u64, result: u64) -> bool {
    result as int == if at < delay { 0 } else { at as int - delay as int }
}

pub open spec fn view_scope_matches_rule(
    requested: &str, requested_admin: bool, actual: &str, actual_admin: bool, matches: bool,
) -> bool {
    matches <==> requested_admin == actual_admin && requested@ == actual@
}

pub open spec fn view_key_matches_rule(requested: &str, actual: &str, matches: bool) -> bool {
    matches <==> requested@ == actual@
}

pub open spec fn view_window_matches_rule(duration: Option<u64>, from: u64, to: u64, matches: bool) -> bool {
    matches <==> (duration.is_none()
        || (duration matches Some(seconds) && from as int + seconds as int == to as int))
}

pub open spec fn view_write_rule(
    key: &str, revision: i64, id: &str, scope: (&str, bool),
    admitted_at: u64, retained_until: u64, reservation: i64, result: &ViewWrite<'_>,
) -> bool {
    &&& result.key@ == key@
    &&& result.revision == revision
    &&& result.job_id@ == id@
    &&& result.principal@ == scope.0@
    &&& result.admin == scope.1
    &&& result.created_at == admitted_at as i64
    &&& result.retain_until == retained_until as i64
    &&& result.reserved_bytes == reservation
}
}
