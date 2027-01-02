verus! {

pub open spec fn admission_minute_rule(at: u64, minute: u64) -> bool {
    &&& minute as int * 60 <= at as int
    &&& (at as int) < (minute as int + 1) * 60
}

pub open spec fn reuse_admission_rule(
    failed: bool, state: Option<&str>, expires_at: u64, at: u64,
    result: Result<()>,
) -> bool {
    let expired = at >= expires_at || (state matches Some(stored)
        && (stored@ == "retired"@ || stored@ == "view_retired"@));
    match result {
        Err(error) if error is Unavailable => failed,
        Err(error) if error is Expired => !failed && expired,
        Ok(()) => !failed && !expired,
        _ => false,
    }
}

pub open spec fn admission_reservation_rule(
    held: i64, ceiling: i64, requested: i64, result: (bool, bool),
) -> bool {
    &&& result.0 <==> held as int <= wrapped_remaining(ceiling, requested)
    &&& result.1 <==> !remaining_fits(ceiling, requested)
}

pub open spec fn remaining_fits(ceiling: i64, requested: i64) -> bool {
    i64::MIN as int <= ceiling as int - requested as int <= i64::MAX as int
}

pub open spec fn wrapped_remaining(ceiling: i64, requested: i64) -> int {
    let remaining = ceiling as int - requested as int;
    if remaining_fits(ceiling, requested) {
        remaining
    } else if remaining > 0 {
        remaining - 18446744073709551616
    } else {
        remaining + 18446744073709551616
    }
}

pub open spec fn admission_capacity_rule(
    global: i64, tenant: i64, global_limit: i64, tenant_limit: i64, requested: i64,
    queued: u64, queue_limit: u64, result: (Result<()>, bool),
) -> bool {
    let global_room = global as int <= wrapped_remaining(global_limit, requested);
    let allowed = global_room && tenant as int <= wrapped_remaining(tenant_limit, requested)
        && queued < queue_limit;
    &&& result.1 <==> (!remaining_fits(global_limit, requested)
        || (global_room && !remaining_fits(tenant_limit, requested)))
    &&& match result.0 {
        Ok(()) => allowed,
        Err(error) => !allowed && error is Busy,
    }
}

pub open spec fn report_replacement_rule(
    id: &str, hash: &str, generation: i64, state: &str, expires: i64, result: &ReportReplacement<'_>,
) -> bool {
    &&& result.id@ == id@
    &&& result.hash@ == hash@
    &&& result.generation == generation
    &&& result.state@ == state@
    &&& result.expires == expires
}

pub open spec fn pending_report_rule(
    hash: &str, principal: &str, admin: bool, at: u64, reservation: i64, result: &PendingReport<'_>,
) -> bool {
    let expiry = at as int + REPORT_TTL_SECONDS as int;
    &&& result.hash@ == hash@
    &&& result.principal@ == principal@
    &&& result.admin == admin
    &&& result.prefix@ == (if admin { "/api/v1/admin/usage/metrics"@ } else { "/api/v1/usage/metrics"@ })
    &&& result.cutoff as int == if at <= FINALIZATION_DELAY_SECONDS { 0 } else { at as int - FINALIZATION_DELAY_SECONDS as int }
    &&& expiry == result.expires as int + (if result.expiry_overflow { 18446744073709551616int } else { 0int })
    &&& result.expiry_overflow <==> expiry > u64::MAX as int
    &&& (at <= i64::MAX as u64 ==> result.created_storage as int == at as int)
    &&& (at > i64::MAX as u64 ==> result.created_storage as int + 18446744073709551616 == at as int)
    &&& (result.expires <= i64::MAX as u64 ==> result.expires_storage as int == result.expires as int)
    &&& (result.expires > i64::MAX as u64 ==> result.expires_storage as int + 18446744073709551616 == result.expires as int)
    &&& result.reserved_bytes == reservation
}

pub open spec fn admission_notice_rule(
    queued: u64, held: i64, reservation: i64, result: (u64, i64, bool),
) -> bool {
    let count = queued as int + 1;
    let bytes = held as int + reservation as int;
    &&& (count <= u64::MAX as int ==> result.0 as int == count)
    &&& (count > u64::MAX as int ==> result.0 == 0)
    &&& (i64::MIN as int <= bytes <= i64::MAX as int ==> result.1 as int == bytes)
    &&& (bytes < i64::MIN as int ==> result.1 as int == bytes + 18446744073709551616)
    &&& (bytes > i64::MAX as int ==> result.1 as int + 18446744073709551616 == bytes)
    &&& result.2 <==> count > u64::MAX as int || bytes < i64::MIN as int || bytes > i64::MAX as int
}
}
