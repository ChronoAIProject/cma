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

}
