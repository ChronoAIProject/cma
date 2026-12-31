use cma_core_store::home_backups::expiry_rules::*;
use cma_sandbox_domain::home_backup::HomeBackupScheduleState;
use vstd::prelude::*;

verus! {

/// What MongoDB answers for one comparison, given a value for each timestamp and the database clock.
spec fn passes(test: HomeBackupTimeTest<'_>, at: spec_fn(Seq<char>) -> int, database: int) -> bool {
    let clock = match test.clock { None => database, Some(given) => at(given@) };
    if test.operator@ == "$gt"@ { at(test.time@) > clock } else { test.operator@ == "$lte"@ && at(test.time@) <= clock }
}

proof fn operators_differ()
    ensures "$gt"@ != "$lte"@,
{
    reveal_strlit("$gt");
    reveal_strlit("$lte");
    assert("$gt"@.len() != "$lte"@.len());
}

fn claim_times(now: Option<u64>, until: Option<u64>) {
    let both = home_backup_claim_times_allowed(Some(1), Some(2));
    let first = home_backup_claim_times_allowed(Some(1), None);
    let second = home_backup_claim_times_allowed(None, Some(2));
    let any = home_backup_claim_times_allowed(now, until);
    assert(both && !first && !second && (any ==> now is Some && until is Some)); // checks home_backup_claim_times_rule with home_backup_expiry_client::claim_times in home_backup_expiry::a_claim_needs_two_canonical_times
}

fn claim_window(now: &str, until: &str, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>, Ghost(database): Ghost<int>) {
    let window = home_backup_claim_window(now, until);
    proof { operators_differ(); }
    let ghost lease = at("$lease.expires_at"@);
    assert((passes(window.new_lease[0], at, database) && passes(window.new_lease[1], at, database) && passes(window.old_lease[0], at, database) && passes(window.old_lease[1], at, database)) == (at(until@) > database && at(until@) > at(now@) && lease <= database && lease <= at(now@))); // checks home_backup_claim_window_rule with home_backup_expiry_client::claim_window in home_backup_expiry::the_filters_keep_their_exact_documents
}

fn retention_ended(now: &str, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>, Ghost(database): Ghost<int>) {
    let tests = home_backup_retention_ended(now);
    proof { operators_differ(); }
    let ghost end = at("$retention.expires_at"@);
    assert((passes(tests[0], at, database) && passes(tests[1], at, database)) == (end <= database && end <= at(now@))); // checks home_backup_retention_end_rule with home_backup_expiry_client::retention_ended in home_backup_expiry::the_filters_keep_their_exact_documents
}

fn deletion_window(now: &str, observed_at: &str, Ghost(at): Ghost<spec_fn(Seq<char>) -> int>, Ghost(database): Ghost<int>) {
    let tests = home_backup_deletion_window(now, observed_at);
    proof { operators_differ(); }
    let ghost lease = at("$lease.expires_at"@);
    assert((passes(tests[0], at, database) && passes(tests[1], at, database) && passes(tests[2], at, database)) == (lease > database && lease > at(now@) && at(observed_at@) <= database)); // checks home_backup_deletion_window_rule with home_backup_expiry_client::deletion_window in home_backup_expiry::a_deletion_needs_its_running_lease_and_evidence
}

fn erasure_parent(state: HomeBackupScheduleState, in_flight: bool, lease: bool) {
    let free = home_backup_erasure_parent_allowed(HomeBackupScheduleState::Erasing, false, false);
    let busy = home_backup_erasure_parent_allowed(HomeBackupScheduleState::Erasing, true, false);
    let leased = home_backup_erasure_parent_allowed(HomeBackupScheduleState::Erasing, false, true);
    let any = home_backup_erasure_parent_allowed(state, in_flight, lease);
    assert(free && !busy && !leased && (any ==> state is Erasing && !in_flight && !lease)); // checks home_backup_erasure_parent_rule with home_backup_expiry_client::erasure_parent in home_backup_expiry::only_an_idle_erasing_schedule_permits_erasure
}

}
