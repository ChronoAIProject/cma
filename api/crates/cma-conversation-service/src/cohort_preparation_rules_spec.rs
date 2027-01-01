verus! {

pub open spec fn cohort_within_limit_rule(count: usize, allowed: bool) -> bool {
    allowed <==> count as nat <= 16
}

pub open spec fn cohort_member_action_rule(
    result: &Result<(), PreparationError>, action: &CohortMemberAction,
) -> bool {
    match action {
        CohortMemberAction::Insert => result is Ok,
        CohortMemberAction::RemoveMissing => result matches Err(PreparationError::AgentMissing),
        CohortMemberAction::Refuse(message) =>
            result matches Err(PreparationError::Failed(original)) && message == original,
    }
}

pub open spec fn cohort_preparation_exit_rule<Value, Failure, Elapsed>(
    timer: PreparationTimer,
    observed: &Result<Result<Value, Failure>, Elapsed>,
    exit: &PreparationExit<Value, Failure>,
) -> bool {
    match exit {
        PreparationExit::Confirmed(value) => observed matches Ok(Ok(original)) && value == original,
        PreparationExit::Refused(failure) => observed matches Ok(Err(original)) && failure == original,
        PreparationExit::TimedOut(actual) => observed is Err && *actual == timer,
    }
}

pub open spec fn cohort_timer_policy_rule(
    timer: PreparationTimer, policy: (u64, &'static str),
) -> bool {
    match timer {
        PreparationTimer::Agent => policy == (10, "Agent log preparation timed out"),
        PreparationTimer::Cohort => policy == (60, "Agent log cohort preparation exceeded 60 seconds"),
    }
}

pub open spec fn cohort_cas_result_rule(
    matched_count: u64, outcome: &Result<(), PreparationError>,
) -> bool {
    if matched_count == 1 {
        outcome is Ok
    } else {
        outcome matches Err(PreparationError::Failed(message))
            && *message == "preparation conflicted with an Agent writer"
    }
}

pub open spec fn cohort_commit_result_rule(
    confirmed: bool, outcome: &Result<(), PreparationError>,
) -> bool {
    if confirmed {
        outcome is Ok
    } else {
        outcome matches Err(PreparationError::Failed(message))
            && *message == "preparation commit unconfirmed; cohort remains disabled"
    }
}

pub open spec fn cohort_checkpoint_result_rule<Checkpoint, Error>(
    observed: &Result<(Checkpoint, bool), Error>,
    outcome: &Result<Checkpoint, PreparationError>,
) -> bool {
    match outcome {
        Ok(retained) => observed matches Ok((original, true)) && retained == original,
        Err(PreparationError::Failed(message)) =>
            !(observed matches Ok((_, true))) && *message == "preparation semantic checkpoint unavailable",
        Err(PreparationError::AgentMissing) => false,
    }
}

}
