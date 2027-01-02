use cma_usage::checkpoint_sweep::*;
use vstd::prelude::*;

verus! {

fn check_skip_periodic_checkpoint(status: Option<&str>, expiry: Option<u64>, now: u64) {
    let skip = skip_periodic_checkpoint(status, expiry, now);
    assert(skip == (status matches Some(value) && value@ == "active"@ && (expiry matches Some(end) && end > now))); // checks skip_periodic_checkpoint_rule with check_skip_periodic_checkpoint in checkpoint_sweep::only_a_covered_active_owner_skips_the_periodic_checkpoint
}

fn check_checkpoint_step(error: u64, before: u64) {
    let mut counts = CheckpointConflicts {
        attempts_exhausted: before, identity_mismatch: 2, state_write_miss: 3,
    };
    let stopped = checkpoint_step(&mut counts, Err(CheckpointFailure::Stop(error)));
    assert(stopped == Err(error)); // checks checkpoint_step_rule as checkpoint_step with check_checkpoint_step in checkpoint_sweep::only_conflicts_advance_the_scan
    assert(counts.attempts_exhausted == before && counts.identity_mismatch == 2 && counts.state_write_miss == 3);
    let next = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)));
    assert(next is Ok);
    assert(counts.identity_mismatch == 2 && counts.state_write_miss == 3);
    assert(before < u64::MAX ==> counts.attempts_exhausted as int == before as int + 1);
    assert(before == u64::MAX ==> counts.attempts_exhausted == before);
    let identity = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::IdentityMismatch)));
    assert(identity is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 3);
    let miss = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss)));
    assert(miss is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 4);
    let unchanged = checkpoint_step::<u64>(&mut counts, Ok(()));
    assert(unchanged is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 4);
}

fn check_checkpoint_attempt(payload: u64, error: u64) {
    let read_only = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::ReadOnly(payload));
    assert(read_only == CheckpointAttemptPlan::Abort(CheckpointAbort::Return(payload))); // checks checkpoint_attempt_rule as checkpoint_attempt_plan with check_checkpoint_attempt in checkpoint_sweep::checkpoint_attempt_keeps_the_transaction_plan
    let recorded = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::Recorded(41));
    assert(recorded == CheckpointAttemptPlan::Commit(41));
    let transient = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::TransientDriver);
    assert(transient == CheckpointAttemptPlan::Abort(CheckpointAbort::Retry));
    let driver = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::Driver(error));
    assert(driver == CheckpointAttemptPlan::Abort(CheckpointAbort::Driver(error)));
    let domain = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::Domain(error));
    assert(domain == CheckpointAttemptPlan::Abort(CheckpointAbort::Domain(error)));
    let conflict = checkpoint_attempt_plan::<u64, u64, u64>(CheckpointAttempt::Conflict(CheckpointConflict::StateWriteMiss));
    assert(conflict == CheckpointAttemptPlan::Abort(CheckpointAbort::Conflict(CheckpointConflict::StateWriteMiss)));
}

fn check_checkpoint_commit(error: u64) {
    let unknown = checkpoint_commit_plan(CheckpointCommit::Unknown(error));
    assert(unknown == CheckpointCommitPlan::Stop(error)); // checks checkpoint_commit_rule as checkpoint_commit_plan with check_checkpoint_commit in checkpoint_sweep::checkpoint_commit_keeps_the_driver_outcome
    let failed = checkpoint_commit_plan(CheckpointCommit::Failed(42u64));
    assert(failed == CheckpointCommitPlan::Stop(42));
    let retry = checkpoint_commit_plan::<u64>(CheckpointCommit::Retry);
    assert(retry is Retry);
    let committed = checkpoint_commit_plan::<u64>(CheckpointCommit::Committed);
    assert(committed is Return);
}

fn check_checkpoint_exhausted() {
    let exhausted = checkpoint_exhausted::<u64>();
    assert(exhausted == CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)); // checks checkpoint_exhausted_rule as checkpoint_exhausted with check_checkpoint_exhausted in checkpoint_sweep::checkpoint_exhaustion_has_its_own_cause
}

fn check_checkpoint_public_error(error: u64) {
    let original = checkpoint_public_error(CheckpointFailure::Stop(error), 91);
    assert(original == error); // checks checkpoint_public_error_rule as checkpoint_public_error with check_checkpoint_public_error in checkpoint_sweep::checkpoint_conflict_is_public_conflict
    let conflict = checkpoint_public_error(CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss), 91u64);
    assert(conflict == 91);
}

fn check_checkpoint_observed_result() {
    let superseded = checkpoint_observed_result(&CheckpointOutcome::<u64>::Superseded, 91u64);
    assert(superseded == Err(91)); // checks checkpoint_observed_result_rule as checkpoint_observed_result with check_checkpoint_observed_result in checkpoint_sweep::only_superseded_observations_return_conflict
    let recorded = checkpoint_observed_result(&CheckpointOutcome::Recorded(23u64), 91u64);
    let unchanged = checkpoint_observed_result(&CheckpointOutcome::<u64>::Unchanged, 91u64);
    assert(recorded == Ok(()) && unchanged == Ok(()));
}

fn check_checkpoint_success(value: u64) {
    let recorded = checkpoint_success::<u64, u64, u64>(CheckpointOutcome::Recorded(value));
    assert(recorded == CheckpointAttempt::Recorded(CheckpointOutcome::Recorded(value))); // checks checkpoint_success_rule as checkpoint_success with check_checkpoint_success in checkpoint_sweep::only_recorded_checkpoint_is_a_write
    let unchanged = checkpoint_success::<u64, u64, u64>(CheckpointOutcome::Unchanged);
    let superseded = checkpoint_success::<u64, u64, u64>(CheckpointOutcome::Superseded);
    assert(unchanged == CheckpointAttempt::ReadOnly(CheckpointOutcome::Unchanged));
    assert(superseded == CheckpointAttempt::ReadOnly(CheckpointOutcome::Superseded));
}

fn check_checkpoint_report() {
    let miss_only = CheckpointConflicts { attempts_exhausted: 0, identity_mismatch: 0, state_write_miss: 1 };
    let report = checkpoint_report(&miss_only);
    assert(report); // checks checkpoint_report_rule as checkpoint_report with check_checkpoint_report in checkpoint_sweep::any_checkpoint_conflict_is_reported
    let report_empty = checkpoint_report(&CheckpointConflicts { attempts_exhausted: 0, identity_mismatch: 0, state_write_miss: 0 });
    assert(!report_empty);
}
}
