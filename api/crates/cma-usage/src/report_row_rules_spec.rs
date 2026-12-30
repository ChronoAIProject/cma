verus! {

pub open spec fn report_row_status_rule(override_status: Option<&str>, lifecycle: RowLifecycleStatus<'_>, stored: &str, result: &str) -> bool {
    &&& (override_status matches Some(status) ==> result@ == status@)
    &&& (override_status.is_none() ==> match lifecycle {
        RowLifecycleStatus::Absent => result@ == stored@,
        RowLifecycleStatus::Unavailable => result@ == "unavailable"@,
        RowLifecycleStatus::Authoritative { parked, status } => {
            &&& (parked ==> result@ == "failed"@)
            &&& (!parked ==> match status {
                Some(status) => result@ == status@,
                None => result@ == stored@,
            })
        },
    })
}

pub open spec fn report_row_purge_at_rule(expires_at: u64, result: Option<i64>) -> bool {
    let exact = 1000 * (expires_at as int + 60);
    match result {
        None => exact > u64::MAX,
        Some(millis) => exact <= u64::MAX && millis == (exact as u64) as i64,
    }
}

}
