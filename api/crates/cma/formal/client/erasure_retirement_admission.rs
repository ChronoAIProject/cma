use cma::store::account_erasure::retirement_executor_rules::*;
use vstd::prelude::*;

verus! {

fn exhausted_retirement_never_credits_finality_or_admits() {
    let exhausted = retirement_step(true, RetirementState::Retiring);
    let inconsistent = retirement_step(true, RetirementState::Retired);
    let complete = retirement_step(false, RetirementState::Retired);
    let waiting = retirement_step(false, RetirementState::Retiring);
    let active = retirement_step(false, RetirementState::Other);
    assert(exhausted is Failed && inconsistent is Failed && complete is Complete && waiting is Wait && active is Admit); // checks retirement_step_rule with exhausted_retirement_never_credits_finality_or_admits in store::account_erasure::executor::sandboxes::tests::retirement_step_and_fresh_census_keep_exact_identity
}

fn only_observed_absence_defers_missing_admission() {
    let absent = retirement_outcome(RetirementAdmission::NotFound, Some(false));
    let retained = retirement_outcome(RetirementAdmission::NotFound, Some(true));
    let unread = retirement_outcome(RetirementAdmission::NotFound, None);
    let busy = retirement_outcome(RetirementAdmission::Busy, None);
    let retry = retirement_outcome(RetirementAdmission::Unavailable, None);
    let damaged = retirement_outcome(RetirementAdmission::Corrupt, None);
    assert(absent is Wait && retained is Failed && unread is Failed && busy is Wait && retry is Retry && damaged is Corrupt); // checks retirement_outcome_rule with only_observed_absence_defers_missing_admission in store::account_erasure::executor::sandboxes::tests::retirement_admission_distinguishes_wait_retry_and_block
}

fn fresh_census_finds_the_last_exact_observation() {
    let invalid: &[RetireObservation<'_>] = &[
        RetireObservation { owner: "other", sandbox: "sbx_1", revision: 7 },
        RetireObservation { owner: "owner", sandbox: "sbx_2", revision: 7 },
        RetireObservation { owner: "owner", sandbox: "sbx_1", revision: 8 },
    ];
    let valid: &[RetireObservation<'_>] = &[
        RetireObservation { owner: "other", sandbox: "sbx_1", revision: 7 },
        RetireObservation { owner: "owner", sandbox: "sbx_2", revision: 7 },
        RetireObservation { owner: "owner", sandbox: "sbx_1", revision: 8 },
        RetireObservation { owner: "owner", sandbox: "sbx_1", revision: 7 },
    ];
    let missing = retains_retire_observation(RetireObservation { owner: "owner", sandbox: "sbx_1", revision: 7 }, invalid);
    let kept = retains_retire_observation(RetireObservation { owner: "owner", sandbox: "sbx_1", revision: 7 }, valid);
    assert(!missing && kept); // checks retained_retire_observation_rule with fresh_census_finds_the_last_exact_observation in store::account_erasure::executor::sandboxes::tests::retirement_step_and_fresh_census_keep_exact_identity
}

fn release_checks_the_sandbox_owner_exactly() {
    let own = release_owner("owner", "owner");
    let foreign = release_owner("other", "owner");
    assert(own && !foreign); // checks release_owner_rule with release_checks_the_sandbox_owner_exactly in store::account_erasure::executor::sandboxes::tests::release_needs_every_observation_and_an_empty_native_census
}

fn release_counts_every_ready_row_and_waits_for_the_last() {
    let complete: &[ReleaseObservation] = &[
        ReleaseObservation { ready: true, count: 2 },
        ReleaseObservation { ready: true, count: 3 },
    ];
    let pending: &[ReleaseObservation] = &[
        ReleaseObservation { ready: true, count: 2 },
        ReleaseObservation { ready: false, count: 3 },
    ];
    let overflow: &[ReleaseObservation] = &[
        ReleaseObservation { ready: true, count: u64::MAX },
        ReleaseObservation { ready: true, count: 1 },
    ];
    let pending_after_overflow: &[ReleaseObservation] = &[
        ReleaseObservation { ready: true, count: u64::MAX },
        ReleaseObservation { ready: true, count: 1 },
        ReleaseObservation { ready: false, count: 0 },
    ];
    proof! {
        reveal_with_fuel(release_count_prefix, 3);
        assert(release_count_prefix(complete@, complete@.len()) == 5);
        assert(release_count_prefix(overflow@, overflow@.len()) == u64::MAX as int + 1);
    }
    let ready = release_summary(complete);
    let waiting = release_summary(pending);
    let excessive = release_summary(overflow);
    let pending_excessive = release_summary(pending_after_overflow);
    assert((ready matches ReleaseSummary::Ready(released) && released.count == 5) && waiting is Waiting && excessive is CountOutOfRange && pending_excessive is Waiting); // checks release_summary_rule with release_counts_every_ready_row_and_waits_for_the_last in store::account_erasure::executor::sandboxes::tests::release_needs_every_observation_and_an_empty_native_census
}

fn release_requires_the_final_census_to_be_empty() {
    let done = release_census(AllReleased { count: 5 }, 0);
    let retained = release_census(AllReleased { count: 5 }, 1);
    assert(done == Some(5u64) && retained.is_none()); // checks release_census_rule with release_requires_the_final_census_to_be_empty in store::account_erasure::executor::sandboxes::tests::release_needs_every_observation_and_an_empty_native_census
}

fn physical_clearance_requires_both_observations() {
    let clear = physical_home_clear(0, 0);
    let live = physical_home_clear(1, 0);
    let unproven = physical_home_clear(0, 1);
    assert(clear && !live && !unproven); // checks physical_home_clear_rule with physical_clearance_requires_both_observations in store::account_erasure::executor::sandboxes::tests::release_needs_every_observation_and_an_empty_native_census
}

}
