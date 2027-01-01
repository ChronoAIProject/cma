use cma_conversation_service::cohort_preparation_rules::{
    cohort_cas_result, cohort_checkpoint_result, cohort_commit_result, cohort_member_action, cohort_preparation_exit,
    cohort_timer_policy, cohort_within_limit, CohortMemberAction, PreparationError, PreparationExit,
    PreparationTimer,
};
use vstd::prelude::*;

verus! {

pub fn check_cohort_within_limit() {
    let empty = cohort_within_limit(0);
    let full = cohort_within_limit(16);
    let too_many = cohort_within_limit(17);
    assert(empty && full && !too_many); // checks cohort_within_limit_rule with check_cohort_within_limit in cohort_preparation_rules::allows_exact_cohort_limit
}

pub fn check_cohort_member_action(message: &'static str) {
    let admitted = cohort_member_action(Ok(()));
    let missing = cohort_member_action(Err(PreparationError::AgentMissing));
    let failed = cohort_member_action(Err(PreparationError::Failed(message)));
    assert(admitted is Insert && missing is RemoveMissing && failed == CohortMemberAction::Refuse(message)); // checks cohort_member_action_rule with check_cohort_member_action in cohort_preparation_rules::only_missing_agent_removes_member
}

pub fn check_cohort_preparation_exit(value: u32, failure: u32) {
    let confirmed = cohort_preparation_exit::<u32,u32,()>(PreparationTimer::Cohort, Ok(Ok(value)));
    let refused = cohort_preparation_exit::<u32,u32,()>(PreparationTimer::Cohort, Ok(Err(failure)));
    let agent = cohort_preparation_exit::<u32,u32,()>(PreparationTimer::Agent, Err(()));
    let cohort = cohort_preparation_exit::<u32,u32,()>(PreparationTimer::Cohort, Err(()));
    assert(confirmed == PreparationExit::Confirmed(value) && refused == PreparationExit::Refused(failure) && agent == PreparationExit::TimedOut(PreparationTimer::Agent) && cohort == PreparationExit::TimedOut(PreparationTimer::Cohort)); // checks cohort_preparation_exit_rule with check_cohort_preparation_exit in cohort_preparation_rules::keeps_failure_or_exact_expired_timer
}

pub fn check_cohort_timer_policy() {
    let agent = cohort_timer_policy(PreparationTimer::Agent);
    let cohort = cohort_timer_policy(PreparationTimer::Cohort);
    assert(agent == (10, "Agent log preparation timed out") && cohort == (60, "Agent log cohort preparation exceeded 60 seconds")); // checks cohort_timer_policy_rule with check_cohort_timer_policy in cohort_preparation_rules::keeps_the_two_deadlines_and_messages
}

pub fn check_cohort_cas_result() {
    let missing = cohort_cas_result(0);
    let exact = cohort_cas_result(1);
    let multiple = cohort_cas_result(2);
    assert(exact is Ok && missing == Err(PreparationError::Failed("preparation conflicted with an Agent writer")) && multiple == missing); // checks cohort_cas_result_rule with check_cohort_cas_result in cohort_preparation_rules::rejects_any_nonexact_cas_count
}

pub fn check_cohort_commit_result() {
    let confirmed = cohort_commit_result(true);
    let unconfirmed = cohort_commit_result(false);
    assert(confirmed is Ok && unconfirmed == Err(PreparationError::Failed("preparation commit unconfirmed; cohort remains disabled"))); // checks cohort_commit_result_rule with check_cohort_commit_result in cohort_preparation_rules::requires_confirmed_commit
}

pub fn check_cohort_checkpoint_result(checkpoint: u32) {
    let accepted = cohort_checkpoint_result::<u32, ()>(Ok((checkpoint, true)));
    let invalid = cohort_checkpoint_result::<u32, ()>(Ok((checkpoint, false)));
    let unavailable = cohort_checkpoint_result::<u32, ()>(Err(()));
    assert(accepted == Ok(checkpoint) && invalid == unavailable && invalid == Err(PreparationError::Failed("preparation semantic checkpoint unavailable"))); // checks cohort_checkpoint_result_rule with check_cohort_checkpoint_result in cohort_preparation_rules::requires_exact_valid_checkpoint
}

}
