verus! {

pub open spec fn home_backup_discovery_page_rule(limit: u16, maximum: u16, allowed: bool) -> bool {
    allowed == (1 <= limit <= maximum)
}

pub open spec fn home_backup_discovery_read_rule(limit: u16, rows: i64) -> bool {
    rows == limit + 1
}

pub open spec fn home_backup_discovery_rows_rule(read: usize, limit: u16, rows: HomeBackupDiscoveryRows) -> bool {
    &&& rows.kept <= limit && rows.kept <= read
    &&& rows.continues == (read > limit)
    &&& rows.kept < limit ==> rows.kept == read
}

pub open spec fn home_backup_home_covered_rule(released: Option<bool>, covered: bool) -> bool {
    covered == (released == Some(false))
}

pub open spec fn home_backup_schedule_step_rule(native: bool, status: SandboxStatus, step: HomeBackupScheduleStep) -> bool {
    let ends = status == SandboxStatus::Retiring || status == SandboxStatus::Retired;
    &&& (step == HomeBackupScheduleStep::Observe <==> !native)
    &&& (step == HomeBackupScheduleStep::Retire <==> native && ends)
    &&& (step == HomeBackupScheduleStep::Ensure <==> native && !ends)
}

pub open spec fn home_backup_stored_schedule_rule(
    stored: Option<HomeBackupRetirementHome<'_>>,
    attached: HomeBackupRetirementHome<'_>,
    found: HomeBackupStoredSchedule,
) -> bool {
    match stored {
        None => found == HomeBackupStoredSchedule::Missing,
        Some(stored) => if super::retirement_rules::home_backup_retirement_home_rule(stored, attached, true) {
            found == HomeBackupStoredSchedule::Present
        } else {
            found == HomeBackupStoredSchedule::Foreign
        },
    }
}

pub open spec fn home_backup_retained_rule(now: &str, test: HomeBackupTimeTest<'_>) -> bool {
    &&& test.operator@ == "$gt"@
    &&& test.time@ == "$retention.expires_at"@
    &&& test.clock matches Some(clock) && clock@ == now@
}

}
