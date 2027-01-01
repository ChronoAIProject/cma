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

pub open spec fn release_owner_rule(owner: &str, subject: &str, owned: bool) -> bool {
    owned <==> owner@ == subject@
}

pub open spec fn release_count_prefix(observed: Seq<ReleaseObservation>, count: nat) -> int
    decreases count,
{
    if count == 0 { 0 }
    else { release_count_prefix(observed, (count - 1) as nat) + observed[count - 1].count }
}

pub open spec fn release_summary_rule(observed: Seq<ReleaseObservation>, summary: ReleaseSummary) -> bool {
    let ready = forall|i: int| 0 <= i < observed.len() ==> observed[i].ready;
    let count = release_count_prefix(observed, observed.len());
    match summary {
        ReleaseSummary::Waiting => !ready,
        ReleaseSummary::CountOutOfRange => ready && count > u64::MAX,
        ReleaseSummary::Ready(released) => ready && released.count == count,
    }
}

pub open spec fn release_census_rule(released: AllReleased, census_count: usize, count: Option<u64>) -> bool {
    count == if census_count == 0 { Some(released.count) } else { None }
}

pub open spec fn physical_home_clear_rule(present: usize, unproven: usize, clear: bool) -> bool {
    clear <==> present == 0 && unproven == 0
}

}
