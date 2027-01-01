use cma_core_store::home_backups::capture_rules::*;
use cma_core_store::home_backups::expiry_rules::HomeBackupTimeTest;
use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupError, HomeBackupLease, HomeBackupSchedule, HomeBackupState,
};
use vstd::prelude::*;

verus! {

/// What MongoDB answers for one comparison, given a value for each timestamp and the database clock.
spec fn answers(test: HomeBackupTimeTest<'_>, at: spec_fn(Seq<char>) -> int, database: int) -> bool {
    let clock = match test.clock { None => database, Some(given) => at(given@) };
    if test.operator@ == "$gt"@ { at(test.time@) > clock } else { test.operator@ == "$lte"@ && at(test.time@) <= clock }
}

proof fn comparisons_differ()
    ensures "$gt"@ != "$lte"@,
{
    reveal_strlit("$gt");
    reveal_strlit("$lte");
    assert("$gt"@.len() != "$lte"@.len());
}

fn capture_period(now: Option<u64>, until: Option<u64>) {
    let open = home_backup_capture_period(Some(5), Some(6));
    let empty = home_backup_capture_period(Some(5), Some(5));
    let unread = home_backup_capture_period(None, Some(6));
    let any = home_backup_capture_period(now, until);
    assert(open == Ok(5) && empty == Err(HomeBackupError::Conflict) && unread is Err && (any is Ok ==> now is Some && until is Some && now->Some_0 < until->Some_0)); // checks home_backup_capture_period_rule with home_backup_capture_client::capture_period in home_backup_capture::a_capture_period_needs_two_times_and_a_later_end
}

fn capture_due(until: &str, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>, Ghost(database): Ghost<int>) {
    let tests = home_backup_capture_due(until);
    proof { comparisons_differ(); }
    assert((answers(tests[0], at, database) && answers(tests[1], at, database) && answers(tests[2], at, database)) == (at("$next_due_at"@) <= database && database < at(until@) && at("$lease.expires_at"@) <= database)); // checks home_backup_capture_due_rule with home_backup_capture_client::capture_due in home_backup_capture::the_capture_filters_keep_their_exact_documents
}

fn capture_live(now: &str, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>, Ghost(database): Ghost<int>) {
    let tests = home_backup_capture_live(now);
    proof { comparisons_differ(); }
    let ghost lease = at("$lease.expires_at"@);
    assert((answers(tests[0], at, database) && answers(tests[1], at, database)) == (lease > at(now@) && lease > database)); // checks home_backup_capture_live_rule with home_backup_capture_client::capture_live in home_backup_capture::the_capture_filters_keep_their_exact_documents
}

fn capture_takeover(previous: &HomeBackup, schedule: &str, ends: Option<u64>, now: u64) {
    let allowed = home_backup_capture_takeover_allowed(previous, schedule, ends, now);
    let running = home_backup_capture_takeover_allowed(previous, schedule, Some(6), 5);
    let ended = home_backup_capture_takeover_allowed(previous, schedule, Some(5), 5);
    assert(!running && (allowed ==> previous.sandbox_id@ == schedule@ && !(previous.state is Ready) && !(previous.state is Deleted)) && (allowed ==> ended)); // checks home_backup_capture_takeover_rule with home_backup_capture_client::capture_takeover in home_backup_capture::an_unfinished_capture_changes_hands_only_after_its_lease
}

fn capture_plan(schedule: &HomeBackupSchedule, backup: &HomeBackup) {
    let second = home_backup_capture_plan_allowed(schedule, true, backup);
    let first = home_backup_capture_plan_allowed(schedule, false, backup);
    assert(!second && (first ==> schedule.lease is Some && backup.epoch == schedule.lease->Some_0.fence && schedule.in_flight is None && backup.source.home_identity@ == schedule.home.home_identity@ && backup.revision == 1)); // checks home_backup_capture_plan_rule with home_backup_capture_client::capture_plan in home_backup_capture::a_new_capture_is_a_pristine_request_of_the_leased_schedule
}

fn optional_text(left: &Option<String>, right: &Option<String>)
    requires left is Some, right is Some, left->Some_0@ != right->Some_0@,
{
    let same = home_backup_same_optional_text(left, left);
    let other = home_backup_same_optional_text(left, right);
    let absent = home_backup_same_optional_text(left, &None);
    assert(same && !other && !absent); // checks home_backup_optional_text_rule with home_backup_capture_client::optional_text in home_backup_capture::only_a_ready_backup_moves_the_ready_pointer
}

fn same_lease(left: &Option<HomeBackupLease>, right: &Option<HomeBackupLease>)
    requires left is Some, right is Some, left->Some_0.fence != right->Some_0.fence,
{
    let same = home_backup_same_lease(left, left);
    let other = home_backup_same_lease(left, right);
    let absent = home_backup_same_lease(left, &None);
    assert(same && !other && !absent); // checks home_backup_same_lease_rule with home_backup_capture_client::same_lease in home_backup_capture::a_running_step_keeps_both_leases_and_its_place
}

fn same_custody(left: &HomeBackupCustody, right: &HomeBackupCustody)
    requires left.auth_key_ids@.len() == 2, right.auth_key_ids@.len() == 2, left.auth_key_ids@[1]@ != right.auth_key_ids@[1]@,
{
    let same = home_backup_same_custody(left, left);
    let other = home_backup_same_custody(left, right);
    assert(same && !other); // checks home_backup_same_custody_rule with home_backup_capture_client::same_custody in home_backup_capture::a_step_keeps_the_immutable_capture_intent
}

fn capture_schedule(claimed: &HomeBackupSchedule, schedule: &HomeBackupSchedule) {
    let same = home_backup_capture_schedule_matches(claimed, schedule);
    assert(same ==> schedule.state is Active && schedule.id@ == claimed.id@ && schedule.next_fence == claimed.next_fence && schedule.home.home_identity@ == claimed.home.home_identity@); // checks home_backup_capture_schedule_rule with home_backup_capture_client::capture_schedule in home_backup_capture::a_step_keeps_the_immutable_capture_intent
}

fn capture_intent(previous: &HomeBackup, backup: &HomeBackup) {
    let same = home_backup_capture_intent_matches(previous, backup);
    assert(same ==> backup.id@ == previous.id@ && backup.epoch == previous.epoch && backup.source.boot_id@ == previous.source.boot_id@ && backup.restore_pins == previous.restore_pins && backup.next_fence == previous.next_fence); // checks home_backup_capture_intent_rule with home_backup_capture_client::capture_intent in home_backup_capture::a_step_keeps_the_immutable_capture_intent
}

fn capture_step(claimed: &HomeBackupSchedule, schedule: &HomeBackupSchedule, previous: HomeBackupState) {
    let started = home_backup_capture_step_allowed(claimed, HomeBackupState::Requested, claimed, HomeBackupState::Creating);
    let skipped = home_backup_capture_step_allowed(claimed, HomeBackupState::Requested, claimed, HomeBackupState::Ready);
    let reopened = home_backup_capture_step_allowed(claimed, HomeBackupState::Failed, claimed, HomeBackupState::Creating);
    let failed = home_backup_capture_step_allowed(claimed, previous, schedule, HomeBackupState::Failed);
    assert(started && !skipped && !reopened && (failed ==> (schedule.last_ready_backup_id is Some == claimed.last_ready_backup_id is Some))); // checks home_backup_capture_step_rule with home_backup_capture_client::capture_step in home_backup_capture::only_a_ready_backup_moves_the_ready_pointer
}

fn capture_transition(
    claimed: &HomeBackupSchedule,
    previous: &HomeBackup,
    other_schedule: &HomeBackupSchedule,
    renamed: &HomeBackup,
    failed: &HomeBackup,
)
    requires
        claimed.state is Active,
        previous.state is Creating,
        other_schedule.state is Active,
        other_schedule.id@ != claimed.id@,
        other_schedule.home == claimed.home,
        other_schedule.next_fence == claimed.next_fence,
        other_schedule.last_ready_at == claimed.last_ready_at,
        other_schedule.last_ready_backup_id == claimed.last_ready_backup_id,
        renamed.state is Creating,
        renamed.id@ == previous.id@,
        renamed.sandbox_id@ == previous.sandbox_id@,
        renamed.epoch == previous.epoch,
        renamed.source == previous.source,
        renamed.custody == previous.custody,
        renamed.cut.requested_at@ == previous.cut.requested_at@,
        renamed.storage.snapshot_class@ == previous.storage.snapshot_class@,
        renamed.storage.snapshot_name@ != previous.storage.snapshot_name@,
        renamed.restore_pins == previous.restore_pins,
        renamed.next_fence == previous.next_fence,
        failed.state is Failed,
{
    let running = home_backup_capture_transition_allowed(claimed, previous, claimed, previous);
    let wrong_schedule = home_backup_capture_transition_allowed(claimed, previous, other_schedule, previous);
    let wrong_snapshot = home_backup_capture_transition_allowed(claimed, previous, claimed, renamed);
    let after_failure = home_backup_capture_transition_allowed(claimed, failed, claimed, failed);
    assert(running && !wrong_schedule && !wrong_snapshot && !after_failure); // checks home_backup_capture_transition_rule with home_backup_capture_client::capture_transition in home_backup_capture::a_step_keeps_the_immutable_capture_intent
}

fn capture_retention() {
    let ready = home_backup_capture_fixes_retention(HomeBackupState::Ready);
    let failed = home_backup_capture_fixes_retention(HomeBackupState::Failed);
    let running = home_backup_capture_fixes_retention(HomeBackupState::Creating);
    let requested = home_backup_capture_fixes_retention(HomeBackupState::Requested);
    assert(ready && !failed && !running && !requested); // checks home_backup_capture_retention_rule with home_backup_capture_client::capture_retention in home_backup_capture::only_a_ready_step_reads_and_fixes_the_history
}

fn capture_lease(claimed: &HomeBackupSchedule, previous: &HomeBackup, schedule: &HomeBackupSchedule, backup: &HomeBackup)
    requires backup.state is Ready,
{
    let settled = home_backup_capture_lease(claimed, previous, schedule, backup);
    assert(settled is Release ==> schedule.in_flight is None && schedule.last_ready_backup_id is Some && schedule.last_ready_backup_id->Some_0@ == backup.id@); // checks home_backup_capture_lease_rule with home_backup_capture_client::capture_lease in home_backup_capture::a_finished_step_releases_both_leases
    assert(!(settled is Keep));
}

}
