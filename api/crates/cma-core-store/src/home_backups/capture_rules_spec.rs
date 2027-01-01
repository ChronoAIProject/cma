use super::expiry_rules::home_backup_time_test;

verus! {

pub open spec fn capture_text(value: Option<String>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn capture_lease_fields(
    value: Option<HomeBackupLease>,
) -> Option<(Seq<char>, Seq<char>, u64, Seq<char>)> {
    match value {
        Some(lease) => Some((lease.holder@, lease.token@, lease.fence, lease.expires_at@)),
        None => None,
    }
}

pub open spec fn home_backup_capture_period_rule(
    now: Option<u64>, until: Option<u64>, result: Result<u64, HomeBackupError>,
) -> bool {
    result == if now is None || until is None {
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    } else if until->Some_0 <= now->Some_0 {
        Err(HomeBackupError::Conflict)
    } else {
        Ok(now->Some_0)
    }
}

pub open spec fn home_backup_capture_due_rule(until: &str, tests: [HomeBackupTimeTest<'_>; 3]) -> bool {
    &&& home_backup_time_test(tests[0], "$lte"@, "$next_due_at"@, None)
    &&& home_backup_time_test(tests[1], "$gt"@, until@, None)
    &&& home_backup_time_test(tests[2], "$lte"@, "$lease.expires_at"@, None)
}

pub open spec fn home_backup_capture_live_rule(now: &str, tests: [HomeBackupTimeTest<'_>; 2]) -> bool {
    &&& home_backup_time_test(tests[0], "$gt"@, "$lease.expires_at"@, Some(now@))
    &&& home_backup_time_test(tests[1], "$gt"@, "$lease.expires_at"@, None)
}

pub open spec fn home_backup_capture_takeover_rule(
    previous: &HomeBackup, schedule_id: &str, lease_ends: Option<u64>, now: u64, allowed: bool,
) -> bool {
    allowed == (previous.sandbox_id@ == schedule_id@
        && (previous.state is Requested || previous.state is Creating)
        && (lease_ends is None || lease_ends->Some_0 <= now))
}

pub open spec fn home_backup_capture_plan_rule(
    schedule: &HomeBackupSchedule, has_backup: bool, backup: &HomeBackup, allowed: bool,
) -> bool {
    allowed == (!has_backup && schedule.in_flight is None && schedule.lease is Some
        && backup.sandbox_id@ == schedule.id@
        && backup.epoch == schedule.lease->Some_0.fence
        && backup.state is Requested && backup.revision == 1
        && backup.lease is None && backup.next_fence == 1
        && backup.source.home_source_id@ == schedule.home.home_source_id@
        && backup.source.home_identity@ == schedule.home.home_identity@)
}

pub open spec fn home_backup_optional_text_rule(
    left: &Option<String>, right: &Option<String>, same: bool,
) -> bool {
    same == (capture_text(*left) == capture_text(*right))
}

pub open spec fn home_backup_same_lease_rule(
    left: &Option<HomeBackupLease>, right: &Option<HomeBackupLease>, same: bool,
) -> bool {
    same == (capture_lease_fields(*left) == capture_lease_fields(*right))
}

pub open spec fn home_backup_same_custody_rule(
    left: &HomeBackupCustody, right: &HomeBackupCustody, same: bool,
) -> bool {
    same == (capture_text(left.encryption_key_version_id) == capture_text(right.encryption_key_version_id)
        && left.auth_key_ids@.len() == right.auth_key_ids@.len()
        && forall|i: int| 0 <= i < left.auth_key_ids@.len()
            ==> (#[trigger] left.auth_key_ids@[i])@ == right.auth_key_ids@[i]@)
}

pub open spec fn home_backup_capture_schedule_rule(
    claimed: &HomeBackupSchedule, schedule: &HomeBackupSchedule, same: bool,
) -> bool {
    same == (schedule.id@ == claimed.id@
        && schedule.home.mode@ == claimed.home.mode@
        && schedule.home.home_source_id@ == claimed.home.home_source_id@
        && schedule.home.home_identity@ == claimed.home.home_identity@
        && capture_text(schedule.home.source_reference) == capture_text(claimed.home.source_reference)
        && schedule.state is Active
        && schedule.next_fence == claimed.next_fence)
}

pub open spec fn home_backup_capture_intent_rule(
    previous: &HomeBackup, backup: &HomeBackup, same: bool,
) -> bool {
    same == (backup.id@ == previous.id@ && backup.sandbox_id@ == previous.sandbox_id@
        && backup.epoch == previous.epoch
        && backup.source.home_source_id@ == previous.source.home_source_id@
        && backup.source.home_identity@ == previous.source.home_identity@
        && backup.source.runtime_generation == previous.source.runtime_generation
        && backup.source.runtime_version@ == previous.source.runtime_version@
        && backup.source.boot_id@ == previous.source.boot_id@
        && home_backup_same_custody_rule(&backup.custody, &previous.custody, true)
        && backup.cut.requested_at@ == previous.cut.requested_at@
        && backup.storage.snapshot_name@ == previous.storage.snapshot_name@
        && backup.storage.snapshot_class@ == previous.storage.snapshot_class@
        && backup.restore_pins == previous.restore_pins
        && backup.next_fence == previous.next_fence)
}

pub open spec fn home_backup_capture_step_rule(
    claimed: &HomeBackupSchedule, previous: HomeBackupState, schedule: &HomeBackupSchedule,
    backup: HomeBackupState, allowed: bool,
) -> bool {
    let forward = (previous is Requested && (backup is Creating || backup is Failed))
        || (previous is Creating && (backup is Creating || backup is Ready || backup is Failed));
    let pointer_changed = capture_text(schedule.last_ready_at) != capture_text(claimed.last_ready_at)
        || capture_text(schedule.last_ready_backup_id) != capture_text(claimed.last_ready_backup_id);
    allowed == (forward && (pointer_changed ==> backup is Ready))
}

pub open spec fn home_backup_capture_transition_rule(
    claimed: &HomeBackupSchedule, previous: &HomeBackup, schedule: &HomeBackupSchedule,
    backup: &HomeBackup, allowed: bool,
) -> bool {
    let original_scope = home_backup_capture_schedule_rule(claimed, schedule, true)
        && home_backup_capture_intent_rule(previous, backup, true);
    let permitted_step = home_backup_capture_step_rule(
        claimed, previous.state, schedule, backup.state, true,
    );
    allowed <==> original_scope && permitted_step
}

pub open spec fn home_backup_capture_retention_rule(state: HomeBackupState, fixes: bool) -> bool {
    fixes == (state is Ready)
}

pub open spec fn home_backup_capture_lease_rule(
    claimed: &HomeBackupSchedule, previous: &HomeBackup, schedule: &HomeBackupSchedule,
    backup: &HomeBackup, lease: HomeBackupCaptureLease,
) -> bool {
    let finished = backup.state is Ready || backup.state is Failed;
    let points_here = capture_text(schedule.last_ready_backup_id) == Some(backup.id@)
        && capture_text(schedule.last_ready_at) == capture_text(backup.cut.ready_at);
    let in_place = schedule.in_flight is Some && schedule.in_flight->Some_0.backup_id@ == backup.id@;
    let same_leases = capture_lease_fields(schedule.lease) == capture_lease_fields(claimed.lease)
        && capture_lease_fields(backup.lease) == capture_lease_fields(previous.lease);
    lease == if finished {
        if schedule.in_flight is None && (backup.state is Ready ==> points_here) {
            HomeBackupCaptureLease::Release
        } else {
            HomeBackupCaptureLease::Refuse
        }
    } else if in_place && same_leases {
        HomeBackupCaptureLease::Keep
    } else {
        HomeBackupCaptureLease::Refuse
    }
}

}
