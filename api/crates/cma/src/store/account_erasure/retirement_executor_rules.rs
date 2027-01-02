//! Decide when the Account worker may credit Sandbox retirement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_executor_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementState {
    Retired,
    Retiring,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementStep {
    Failed,
    Complete,
    Wait,
    Admit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_step_rule(exhausted, state, step)))]
pub fn retirement_step(exhausted: bool, state: RetirementState) -> RetirementStep {
    if exhausted {
        return RetirementStep::Failed;
    }
    match state {
        RetirementState::Retired => RetirementStep::Complete,
        RetirementState::Retiring => RetirementStep::Wait,
        RetirementState::Other => RetirementStep::Admit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementAdmission {
    Admitted,
    Conflict,
    Busy,
    NotFound,
    Unavailable,
    Corrupt,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementOutcome {
    Wait,
    Retry,
    Corrupt,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures retirement_outcome_rule(admission, same_observation, outcome)))]
pub fn retirement_outcome(
    admission: RetirementAdmission,
    same_observation: Option<bool>,
) -> RetirementOutcome {
    match admission {
        RetirementAdmission::Admitted
        | RetirementAdmission::Conflict
        | RetirementAdmission::Busy => RetirementOutcome::Wait,
        RetirementAdmission::NotFound if same_observation == Some(false) => RetirementOutcome::Wait,
        RetirementAdmission::Unavailable => RetirementOutcome::Retry,
        RetirementAdmission::Corrupt => RetirementOutcome::Corrupt,
        RetirementAdmission::NotFound | RetirementAdmission::Other => RetirementOutcome::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetireObservation<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retained_retire_observation_rule(&expected, candidates@, found)))]
pub fn retains_retire_observation(
    expected: RetireObservation<'_>,
    candidates: &[RetireObservation<'_>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= candidates.len(),
            forall|i: int| 0 <= i < index ==> !retire_observation_equal(&expected, &candidates@[i]),
        decreases candidates.len() - index,
    ))]
    while index < candidates.len() {
        let candidate = &candidates[index];
        if candidate.owner == expected.owner
            && candidate.sandbox == expected.sandbox
            && candidate.revision == expected.revision
        {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReleaseObservation {
    pub ready: bool,
    pub count: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllReleased {
    pub count: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReleaseSummary {
    Waiting,
    CountOutOfRange,
    Ready(AllReleased),
}

#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures release_owner_rule(owner, subject, owned)))]
pub fn release_owner(owner: &str, subject: &str) -> bool {
    owner == subject
}

/// Require every owned Sandbox result and keep the total acknowledged count.
#[cfg_attr(verus_keep_ghost, verus_spec(summary => ensures release_summary_rule(observed@, summary)))]
pub fn release_summary(observed: &[ReleaseObservation]) -> ReleaseSummary {
    let mut count = Some(0u64);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|i: int| 0 <= i < index ==> observed@[i].ready,
            count.is_some() <==> release_count_prefix(observed@, index as nat) <= u64::MAX,
            count.is_some() ==> count->Some_0 == release_count_prefix(observed@, index as nat),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let row = &observed[index];
        if !row.ready {
            return ReleaseSummary::Waiting;
        }
        if let Some(previous) = count {
            count = previous.checked_add(row.count);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(release_count_prefix, 2); }
        index += 1;
    }
    match count {
        Some(count) => ReleaseSummary::Ready(AllReleased { count }),
        None => ReleaseSummary::CountOutOfRange,
    }
}

/// A complete Home release still needs an empty final native census.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures release_census_rule(released, census_count, count)))]
pub fn release_census(released: AllReleased, census_count: usize) -> Option<u64> {
    if census_count == 0 {
        Some(released.count)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures physical_home_clear_rule(present, unproven, clear)))]
pub fn physical_home_clear(present: usize, unproven: usize) -> bool {
    present == 0 && unproven == 0
}
