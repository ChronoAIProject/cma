use cma_core_store::home_backups::discovery_rules::*;
use cma_core_store::home_backups::retirement_rules::HomeBackupRetirementHome;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn check_home_backup_discovery_page() {
    let none = home_backup_discovery_page_allowed(0, 200);
    let one = home_backup_discovery_page_allowed(1, 200);
    let full = home_backup_discovery_page_allowed(200, 200);
    let beyond = home_backup_discovery_page_allowed(201, 200);
    assert(!none && one && full && !beyond); // checks home_backup_discovery_page_rule with check_home_backup_discovery_page in home_backup_discovery::a_page_asks_for_one_row_up_to_the_maximum
}

fn check_home_backup_discovery_read(limit: u16) {
    let rows = home_backup_discovery_read_limit(limit);
    assert(rows == limit + 1); // checks home_backup_discovery_read_rule with check_home_backup_discovery_read in home_backup_discovery::one_row_beyond_the_page_is_read
}

fn check_home_backup_discovery_rows() {
    let partial = home_backup_discovery_rows(1, 2);
    let full = home_backup_discovery_rows(2, 2);
    let more = home_backup_discovery_rows(3, 2);
    assert(partial.kept == 1 && !partial.continues && full.kept == 2 && !full.continues && more.kept == 2 && more.continues); // checks home_backup_discovery_rows_rule with check_home_backup_discovery_rows in home_backup_discovery::only_the_extra_row_continues_the_discovery
}

fn check_home_backup_home_covered() {
    let kept = home_backup_home_covered(Some(false));
    let released = home_backup_home_covered(Some(true));
    let absent = home_backup_home_covered(None);
    assert(kept && !released && !absent); // checks home_backup_home_covered_rule with check_home_backup_home_covered in home_backup_discovery::a_released_or_missing_home_is_not_covered
}

fn check_home_backup_schedule_step(status: SandboxStatus) {
    let legacy = home_backup_schedule_step(false, status);
    let retiring = home_backup_schedule_step(true, SandboxStatus::Retiring);
    let retired = home_backup_schedule_step(true, SandboxStatus::Retired);
    let active = home_backup_schedule_step(true, SandboxStatus::Active);
    assert((legacy matches HomeBackupScheduleStep::Observe) && (retiring matches HomeBackupScheduleStep::Retire) && (retired matches HomeBackupScheduleStep::Retire) && (active matches HomeBackupScheduleStep::Ensure)); // checks home_backup_schedule_step_rule with check_home_backup_schedule_step in home_backup_discovery::only_a_native_home_is_scheduled_until_its_sandbox_retires
}

fn check_home_backup_stored_schedule(mode: &str, source: &str, identity: &str, other: &str)
    requires
        other@ != identity@,
{
    let attached = HomeBackupRetirementHome { mode, source_id: source, identity, reference: None };
    let moved = HomeBackupRetirementHome { mode, source_id: source, identity: other, reference: None };
    let missing = home_backup_stored_schedule(None, attached);
    let present = home_backup_stored_schedule(Some(attached), attached);
    let foreign = home_backup_stored_schedule(Some(moved), attached);
    assert((missing matches HomeBackupStoredSchedule::Missing) && (present matches HomeBackupStoredSchedule::Present) && (foreign matches HomeBackupStoredSchedule::Foreign)); // checks home_backup_stored_schedule_rule with check_home_backup_stored_schedule in home_backup_discovery::a_schedule_of_another_home_is_foreign
}

fn check_home_backup_retained(now: &str) {
    let test = home_backup_retained(now);
    assert(test.operator@ == "$gt"@ && test.time@ == "$retention.expires_at"@ && (test.clock matches Some(clock) && clock@ == now@)); // checks home_backup_retained_rule with check_home_backup_retained in home_backup_discovery::a_ready_backup_counts_while_its_retention_runs
}

}
