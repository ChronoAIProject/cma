verus! {

pub open spec fn home_backup_claim_times_rule(
    now: Option<u64>, until: Option<u64>, allowed: bool,
) -> bool {
    allowed == (now is Some && until is Some)
}

/// The operator, the compared time and the clock have exactly this text.
pub open spec fn home_backup_time_test(
    test: HomeBackupTimeTest<'_>, operator: Seq<char>, time: Seq<char>, clock: Option<Seq<char>>,
) -> bool {
    &&& test.operator@ == operator
    &&& test.time@ == time
    &&& match (test.clock, clock) {
        (None, None) => true,
        (Some(given), Some(expected)) => given@ == expected,
        _ => false,
    }
}

pub open spec fn home_backup_claim_window_rule(
    now: &str, until: &str, window: HomeBackupClaimWindow<'_>,
) -> bool {
    &&& home_backup_time_test(window.new_lease[0], "$gt"@, until@, None)
    &&& home_backup_time_test(window.new_lease[1], "$gt"@, until@, Some(now@))
    &&& home_backup_time_test(window.old_lease[0], "$lte"@, "$lease.expires_at"@, None)
    &&& home_backup_time_test(window.old_lease[1], "$lte"@, "$lease.expires_at"@, Some(now@))
}

pub open spec fn home_backup_retention_end_rule(
    now: &str, tests: [HomeBackupTimeTest<'_>; 2],
) -> bool {
    &&& home_backup_time_test(tests[0], "$lte"@, "$retention.expires_at"@, None)
    &&& home_backup_time_test(tests[1], "$lte"@, "$retention.expires_at"@, Some(now@))
}

pub open spec fn home_backup_deletion_window_rule(
    now: &str, observed_at: &str, tests: [HomeBackupTimeTest<'_>; 3],
) -> bool {
    &&& home_backup_time_test(tests[0], "$gt"@, "$lease.expires_at"@, None)
    &&& home_backup_time_test(tests[1], "$gt"@, "$lease.expires_at"@, Some(now@))
    &&& home_backup_time_test(tests[2], "$lte"@, observed_at@, None)
}

pub open spec fn home_backup_erasure_parent_rule(
    state: HomeBackupScheduleState, has_in_flight: bool, has_lease: bool, allowed: bool,
) -> bool {
    allowed == (state is Erasing && has_in_flight == false && has_lease == false)
}

}
