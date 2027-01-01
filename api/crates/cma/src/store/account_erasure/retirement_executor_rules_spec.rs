verus! {

pub open spec fn retirement_step_rule(exhausted: bool, state: RetirementState, step: RetirementStep) -> bool {
    match step {
        RetirementStep::Failed => exhausted,
        RetirementStep::Complete => !exhausted && state is Retired,
        RetirementStep::Wait => !exhausted && state is Retiring,
        RetirementStep::Admit => !exhausted && state is Other,
    }
}

pub open spec fn retirement_outcome_rule(
    admission: RetirementAdmission, same_observation: Option<bool>, outcome: RetirementOutcome,
) -> bool {
    let wait = admission is Admitted || admission is Conflict || admission is Busy
        || (admission is NotFound && same_observation == Some(false));
    match outcome {
        RetirementOutcome::Wait => wait,
        RetirementOutcome::Retry => admission is Unavailable,
        RetirementOutcome::Corrupt => admission is Corrupt,
        RetirementOutcome::Failed => !wait && !(admission is Unavailable) && !(admission is Corrupt),
    }
}

pub open spec fn retire_observation_equal(expected: &RetireObservation, candidate: &RetireObservation) -> bool {
    expected.owner@ == candidate.owner@ && expected.sandbox@ == candidate.sandbox@
        && expected.revision == candidate.revision
}

pub open spec fn retained_retire_observation_rule(
    expected: &RetireObservation, candidates: Seq<RetireObservation>, found: bool,
) -> bool {
    found <==> exists|index: int| 0 <= index < candidates.len() && retire_observation_equal(expected, &candidates[index])
}

}
