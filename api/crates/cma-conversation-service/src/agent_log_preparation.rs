//! Serial, bounded preparation before an explicit cohort can use trusted reads.

use crate::cohort_preparation_rules::{
    cohort_member_action, cohort_preparation_exit, cohort_timer_policy, cohort_within_limit,
    CohortMemberAction, PreparationError, PreparationExit, PreparationTimer,
};
use cma_types::AgentId;
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

// formal: core — Apply the checked admission action to the current member and report a missing member after removal. | cohort_preparation_rules::cohort_member_action
pub fn admit_prepared_agent(
    admitted: &mut BTreeSet<AgentId>,
    id: &AgentId,
    result: Result<(), PreparationError>,
    record_missing: impl FnOnce(&AgentId),
) -> Result<(), String> {
    match cohort_member_action(result) {
        CohortMemberAction::Insert => {
            admitted.insert(id.clone());
        }
        CohortMemberAction::RemoveMissing => {
            admitted.remove(id);
            record_missing(id);
        }
        CohortMemberAction::Refuse(message) => return Err(message.into()),
    }
    Ok(())
}

// formal: core — Apply the checked cap before the first clock read. The nested Tokio timers use the checked durations and forward the first refusal or the exact expired timer. | cohort_preparation_rules::cohort_within_limit | cohort_preparation_rules::cohort_timer_policy | cohort_preparation_rules::cohort_preparation_exit
pub async fn prepare_cohort<T>(
    mut state: T,
    ids: &[AgentId],
    now: impl Fn() -> Instant,
    mut prepare_agent: impl AsyncFnMut(&mut T, &AgentId) -> Result<(), String>,
) -> Result<T, String> {
    if !cohort_within_limit(ids.len()) {
        return Err("Agent log admission cohort exceeds preparation budget".into());
    }
    let cohort_timer = PreparationTimer::Cohort;
    let agent_timer = PreparationTimer::Agent;
    let (cohort_seconds, _) = cohort_timer_policy(cohort_timer);
    let (agent_seconds, _) = cohort_timer_policy(agent_timer);
    let result = timeout_at(now() + Duration::from_secs(cohort_seconds), async {
        for id in ids {
            let attempt = timeout_at(
                now() + Duration::from_secs(agent_seconds),
                prepare_agent(&mut state, id),
            )
            .await;
            match cohort_preparation_exit(agent_timer, attempt) {
                PreparationExit::Confirmed(()) => {}
                PreparationExit::Refused(error) => return Err(error),
                PreparationExit::TimedOut(timer) => {
                    return Err(cohort_timer_policy(timer).1.into())
                }
            }
        }
        Ok(state)
    })
    .await;
    match cohort_preparation_exit(cohort_timer, result) {
        PreparationExit::Confirmed(prepared) => Ok(prepared),
        PreparationExit::Refused(error) => Err(error),
        PreparationExit::TimedOut(timer) => Err(cohort_timer_policy(timer).1.into()),
    }
}
