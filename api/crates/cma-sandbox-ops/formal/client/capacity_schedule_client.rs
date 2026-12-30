use cma_sandbox_ops::capacity_scheduler_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_capacity_recovery_lane_rule(expired: bool) {
    let selected = capacity_recovery_lane(expired);
    assert(selected.1 < 2 && selected.2 != expired);
    let admitted = capacity_recovery_lane(false);
    assert(admitted.0 is Admitted && admitted.1 == 0);
    let expired = capacity_recovery_lane(true);
    assert(expired.0 is ExpiredLease && expired.1 == 1); // checks capacity_recovery_lane_rule with capacity_schedule_client::check_capacity_recovery_lane_rule in capacity_scheduler::capacity_recovery_lane_rule
}

pub fn check_capacity_sweep_action_rule(installed: bool, queued: usize) {
    let action = capacity_sweep_action(installed, queued);
    assert(action is Discover ==> queued == 0);
    let discover = capacity_sweep_action(true, 0);
    assert(discover is Discover);
    let drain = capacity_sweep_action(true, 2);
    assert(drain is Drain);
    let refused = capacity_sweep_action(false, 2);
    assert(refused is WaitForSchema); // checks capacity_sweep_action_rule with capacity_schedule_client::check_capacity_sweep_action_rule in capacity_scheduler::capacity_sweep_action_rule
}

pub fn check_capacity_recovery_page_rule(count: usize) {
    let allowed = capacity_recovery_page(count);
    assert(count <= 32 ==> allowed);
    let boundary = capacity_recovery_page(32);
    assert(boundary);
    let oversized = capacity_recovery_page(33);
    assert(!oversized); // checks capacity_recovery_page_rule with capacity_schedule_client::check_capacity_recovery_page_rule in capacity_scheduler::capacity_recovery_page_rule
}

pub fn check_capacity_recovery_claims_rule(queued: usize) {
    let claims = capacity_recovery_claims(queued);
    assert(claims <= queued);
    let one = capacity_recovery_claims(1);
    assert(one == 1);
    let waiting = capacity_recovery_claims(32);
    assert(waiting == 2); // checks capacity_recovery_claims_rule with capacity_schedule_client::check_capacity_recovery_claims_rule in capacity_scheduler::capacity_recovery_claims_rule
}

pub fn check_recorded_capacity_completion_rule(recorded: Option<bool>) {
    let completed = recorded_capacity_completion(recorded);
    assert(completed && recorded.is_some() ==> recorded.unwrap());
    let completed = recorded_capacity_completion(Some(true));
    assert(completed);
    let missing = recorded_capacity_completion(None);
    assert(!missing); // checks recorded_capacity_completion_rule with capacity_schedule_client::check_recorded_capacity_completion_rule in capacity_scheduler::recorded_capacity_completion_rule
}

pub fn check_capacity_recovery_counts_rule(outcome: Result<bool, ()>) {
    let counts = capacity_recovery_counts(outcome);
    assert(outcome.is_ok() ==> counts.1 == 0);
    let completed = capacity_recovery_counts(Ok(true));
    assert(completed == (1, 0));
    let incomplete = capacity_recovery_counts(Ok(false));
    assert(incomplete == (0, 0));
    let refused = capacity_recovery_counts(Err(()));
    assert(refused == (0, 1)); // checks capacity_recovery_counts_rule with capacity_schedule_client::check_capacity_recovery_counts_rule in capacity_scheduler::capacity_recovery_counts_rule
}
}
