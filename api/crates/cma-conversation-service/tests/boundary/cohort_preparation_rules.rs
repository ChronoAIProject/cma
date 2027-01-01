use cma_conversation_service::cohort_preparation_rules::{
    cohort_cas_result, cohort_checkpoint_result, cohort_commit_result, cohort_member_action,
    cohort_preparation_exit, cohort_timer_policy, cohort_within_limit, CohortMemberAction,
    PreparationError, PreparationExit, PreparationTimer,
};

#[test]
fn allows_exact_cohort_limit() {
    assert!(cohort_within_limit(0));
    assert!(cohort_within_limit(16));
    assert!(!cohort_within_limit(17));
}

#[test]
fn only_missing_agent_removes_member() {
    assert_eq!(cohort_member_action(Ok(())), CohortMemberAction::Insert);
    assert_eq!(
        cohort_member_action(Err(PreparationError::AgentMissing)),
        CohortMemberAction::RemoveMissing
    );
    assert_eq!(
        cohort_member_action(Err(PreparationError::Failed(
            "preparation lookup unavailable"
        ))),
        CohortMemberAction::Refuse("preparation lookup unavailable"),
    );
}

#[test]
fn keeps_failure_or_exact_expired_timer() {
    assert_eq!(
        cohort_preparation_exit::<_, &str, ()>(PreparationTimer::Cohort, Ok(Ok(16))),
        PreparationExit::Confirmed(16)
    );
    assert_eq!(
        cohort_preparation_exit::<(), _, ()>(
            PreparationTimer::Cohort,
            Ok(Err("preparation metadata invalid"))
        ),
        PreparationExit::Refused("preparation metadata invalid"),
    );
    assert_eq!(
        cohort_preparation_exit::<(), &str, ()>(PreparationTimer::Agent, Err(())),
        PreparationExit::TimedOut(PreparationTimer::Agent),
    );
    assert_eq!(
        cohort_preparation_exit::<(), &str, ()>(PreparationTimer::Cohort, Err(())),
        PreparationExit::TimedOut(PreparationTimer::Cohort),
    );
}

#[test]
fn keeps_the_two_deadlines_and_messages() {
    assert_eq!(
        cohort_timer_policy(PreparationTimer::Agent),
        (10, "Agent log preparation timed out"),
    );
    assert_eq!(
        cohort_timer_policy(PreparationTimer::Cohort),
        (60, "Agent log cohort preparation exceeded 60 seconds"),
    );
}

#[test]
fn rejects_any_nonexact_cas_count() {
    for count in [0, 2, u64::MAX] {
        assert_eq!(
            cohort_cas_result(count),
            Err(PreparationError::Failed(
                "preparation conflicted with an Agent writer"
            )),
        );
    }
    assert_eq!(cohort_cas_result(1), Ok(()));
}

#[test]
fn requires_confirmed_commit() {
    assert_eq!(cohort_commit_result(true), Ok(()));
    assert_eq!(
        cohort_commit_result(false),
        Err(PreparationError::Failed(
            "preparation commit unconfirmed; cohort remains disabled"
        )),
    );
}

#[test]
fn requires_exact_valid_checkpoint() {
    assert_eq!(cohort_checkpoint_result::<_, u32>(Ok((71, true))), Ok(71));
    let expected = Err(PreparationError::Failed(
        "preparation semantic checkpoint unavailable",
    ));
    assert_eq!(
        cohort_checkpoint_result::<_, u32>(Ok((71, false))),
        expected
    );
    assert_eq!(cohort_checkpoint_result::<i32, _>(Err(19)), expected);
}
