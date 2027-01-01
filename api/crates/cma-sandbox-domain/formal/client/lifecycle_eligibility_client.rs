use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_domain::lifecycle_blocker::SandboxLifecycleBlocker;
use cma_sandbox_domain::sandbox::lifecycle_eligibility::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_pause_eligibility_blockers() {
    let no_runtime = check_pause_eligibility(SandboxStatus::Active, false, true, true, true);
    let capture = check_pause_eligibility(SandboxStatus::Active, true, true, true, true);
    let claimed = check_pause_eligibility(SandboxStatus::Active, true, false, false, true);
    let accepted = check_pause_eligibility(SandboxStatus::Active, true, false, false, false);
    assert(no_runtime == Err(SandboxLifecycleBlocker::NotActive) && capture == Err(SandboxLifecycleBlocker::CheckpointInProgress) && claimed == Err(SandboxLifecycleBlocker::WorkInProgress) && accepted is Ok); // checks pause_eligibility_rule with lifecycle_eligibility_client::check_pause_eligibility_blockers in lifecycle_eligibility::pause_and_revive_keep_the_original_blocker_precedence
}

pub fn check_revive_eligibility_blockers() {
    let active = check_revive_eligibility(SandboxStatus::Active, true, true);
    let claimed = check_revive_eligibility(SandboxStatus::Paused, true, false);
    let pending = check_revive_eligibility(SandboxStatus::Paused, false, true);
    let accepted = check_revive_eligibility(SandboxStatus::Paused, false, false);
    assert(active == Err(SandboxLifecycleBlocker::NotPaused) && claimed == Err(SandboxLifecycleBlocker::WorkInProgress) && pending == Err(SandboxLifecycleBlocker::WorkInProgress) && accepted is Ok); // checks revive_eligibility_rule with lifecycle_eligibility_client::check_revive_eligibility_blockers in lifecycle_eligibility::pause_and_revive_keep_the_original_blocker_precedence
}

pub fn check_pause_cancellation_eligibility(lease: &ActiveOpLease, rollback: &ActiveOpLease)
    requires
        lease_facts(lease).1 is PauseSandbox,
        lease_facts(lease).7 is Executing,
        lease_facts(rollback).1 is PauseSandbox,
        lease_facts(rollback).7 is FencingRollback,
{
    let accepted = pause_cancellation_eligible(SandboxStatus::Pausing, true, Some(lease));
    let missing = pause_cancellation_eligible(SandboxStatus::Pausing, false, Some(lease));
    let fenced = pause_cancellation_eligible(SandboxStatus::Pausing, true, Some(rollback));
    let absent = pause_cancellation_eligible(SandboxStatus::Pausing, true, None);
    assert(accepted && !missing && !fenced && !absent); // checks pause_cancellation_eligibility_rule with lifecycle_eligibility_client::check_pause_cancellation_eligibility in lifecycle_eligibility::pause_cancellation_requires_a_live_runtime_and_an_executing_pause
}

pub fn check_pause_cancellation_plan(lease: &ActiveOpLease, at: &str, bad_at: &str, seconds: u64)
    requires
        lease_facts(lease).1 is PauseSandbox,
        lease_facts(lease).7 is Executing,
        timestamp(at.spec_bytes(), Some(seconds)),
        timestamp(bad_at.spec_bytes(), None),
{
    let plan = plan_pause_cancellation(SandboxStatus::Pausing, true, Some(lease), at, 7);
    let exhausted = plan_pause_cancellation(SandboxStatus::Pausing, true, Some(lease), at, u64::MAX);
    let bad_stamp = plan_pause_cancellation(SandboxStatus::Pausing, true, Some(lease), bad_at, 7);
    let inactive = plan_pause_cancellation(SandboxStatus::Active, true, Some(lease), at, 7);
    let ghost exact_revision = plan is Ok && plan->Ok_0.revision == Some(8) && plan->Ok_0.phase is FencingRollback;
    let ghost no_revision = exhausted is Ok && exhausted->Ok_0.revision is None && exhausted->Ok_0.phase is FencingRollback;
    let ghost refused = cma_sandbox_domain::SandboxModelError::InvalidValue { field: "sandbox.pause_cancellation" };
    assert(exact_revision && no_revision && bad_stamp == Err(refused) && inactive == Err(refused)); // checks pause_cancellation_plan_rule with lifecycle_eligibility_client::check_pause_cancellation_plan in lifecycle_eligibility::pause_cancellation_writes_one_revision_and_preserves_the_numbered_lease
}

} // verus!
