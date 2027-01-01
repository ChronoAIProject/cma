//! Choose what the admission of a Pause, a Revive or an image update may do with a retained Sandbox.

use super::revive_publication::rules::revived_agent_is_own;
use crate::work_schema::envelope::rules::StoredGeneration;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_admission_rules_spec.rs");

/// Why a Pause is admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    Manual,
    PrepaidFunding,
    Inactivity,
    SpendStop,
    CreditStop,
}

/// The input to a retained Pause, including any inactivity time or credit evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedPauseCause<'a, C> {
    Manual,
    PrepaidFunding,
    Inactivity { eligible_at: &'a str },
    SpendStop,
    CreditStop(C),
}

/// Rule — The reason of a retained Pause keeps the exact cause, independent of its evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures retained_pause_reason_rule(cause, reason)))]
pub fn pause_reason<C>(cause: &RetainedPauseCause<'_, C>) -> PauseReason {
    match cause {
        RetainedPauseCause::Manual => PauseReason::Manual,
        RetainedPauseCause::PrepaidFunding => PauseReason::PrepaidFunding,
        RetainedPauseCause::Inactivity { .. } => PauseReason::Inactivity,
        RetainedPauseCause::SpendStop => PauseReason::SpendStop,
        RetainedPauseCause::CreditStop(_) => PauseReason::CreditStop,
    }
}

/// The next step of the quiet gate for a Pause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietPause {
    Check,
    Accept,
    Refuse,
}

/// What an Agent still has to do. `T` names a running turn and `R` the reason of a requested stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentActivity<T, R> {
    pub active_turn: Option<T>,
    pub settled: bool,
    pub stop_reason: Option<R>,
    pub queued: usize,
}

/// What the admission of a Pause does with one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkingStep {
    Keep,
    Refuse,
    Park,
}

/// The runtime generation that a row has used so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedGeneration {
    Used(u64),
    Negative,
    Invalid,
}

/// Rule — A Pause for inactivity or for a reached spending limit waits for quiet Agents. No other Pause does. A credit stop has its own check of the settled turns.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures quiet_pause_rule(reason, waits)))]
pub fn pause_waits_for_quiet(reason: PauseReason) -> bool {
    matches!(reason, PauseReason::Inactivity | PauseReason::SpendStop)
}

/// Rule — A nonwaiting Pause accepts without inspecting the cohort. A waiting Pause must check it and accept only a quiet one.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures quiet_pause_step_rule(reason, cohort, step)))]
pub fn quiet_pause_step(reason: PauseReason, cohort: Option<bool>) -> QuietPause {
    if !pause_waits_for_quiet(reason) {
        return QuietPause::Accept;
    }
    match cohort {
        None => QuietPause::Check,
        Some(true) => QuietPause::Accept,
        Some(false) => QuietPause::Refuse,
    }
}

/// Rule — An Agent is quiet without a turn, without open work, without a requested stop and without a queued message.
#[cfg_attr(verus_keep_ghost, verus_spec(quiet => ensures quiet_activity_rule(activity, quiet)))]
pub fn agent_is_quiet<T, R>(activity: &AgentActivity<T, R>) -> bool {
    activity.active_turn.is_none()
        && activity.settled
        && activity.stop_reason.is_none()
        && activity.queued == 0
}

/// Rule — A waiting Pause accepts only a quiet Agent that is ready or already paused.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures quiet_participant_rule(status, activity, accepted)))]
pub fn pause_accepts_agent<T, R>(status: AgentStatus, activity: &AgentActivity<T, R>) -> bool {
    matches!(status, AgentStatus::Ready | AgentStatus::Paused) && agent_is_quiet(activity)
}

/// Rule — A starting or paused Agent is kept as it is, and refused when it has a turn or a turn timeout. Every other one is parked.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures parking_step_rule(status, active_turn, turn_timeout, step)))]
pub fn parking_step<T, D>(
    status: AgentStatus,
    active_turn: Option<T>,
    turn_timeout: Option<D>,
) -> ParkingStep {
    if !matches!(status, AgentStatus::Starting | AgentStatus::Paused) {
        ParkingStep::Park
    } else if active_turn.is_some() || turn_timeout.is_some() {
        ParkingStep::Refuse
    } else {
        ParkingStep::Keep
    }
}

/// Rule — An image update parks only a ready, quiet Agent of its own Sandbox and owner that has no turn timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(parks => ensures update_agent_parking_rule(agent, sandbox, status, activity, turn_timeout, parks)))]
pub fn update_parks_agent<T, R, D>(
    agent: (&str, &str),
    sandbox: (&str, &str),
    status: AgentStatus,
    activity: &AgentActivity<T, R>,
    turn_timeout: Option<D>,
) -> bool {
    revived_agent_is_own(agent, sandbox)
        && matches!(status, AgentStatus::Ready)
        && agent_is_quiet(activity)
        && turn_timeout.is_none()
}

/// Rule — A Pause needs a named runtime image. A stored generation, if present, must agree with the running generation.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures admitted_generation_rule(image, stored, running, agrees)))]
pub fn pause_runtime_agrees(image: &str, stored: StoredGeneration, running: i64) -> bool {
    !image.is_empty()
        && match stored {
            StoredGeneration::Absent | StoredGeneration::Null => true,
            StoredGeneration::Integer(stored) => stored == running,
            StoredGeneration::Other => false,
        }
}

/// Rule — Only an image update can park the Agents of a staged image update.
#[cfg_attr(verus_keep_ghost, verus_spec(parks => ensures update_parking_kind_rule(kind, parks)))]
pub fn update_parking_kind(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage)
}

/// Rule — A row without a generation has used none. A negative one and one of another type are told apart.
#[cfg_attr(verus_keep_ghost, verus_spec(saved => ensures saved_generation_rule(stored, saved)))]
pub fn saved_generation(stored: StoredGeneration) -> SavedGeneration {
    match stored {
        StoredGeneration::Absent | StoredGeneration::Null => SavedGeneration::Used(0),
        StoredGeneration::Integer(stored) if stored >= 0 => SavedGeneration::Used(stored as u64),
        StoredGeneration::Integer(_) => SavedGeneration::Negative,
        StoredGeneration::Other => SavedGeneration::Invalid,
    }
}

/// Rule — Only a requested Revive takes a waiting update with it, and only to another image.
#[cfg_attr(verus_keep_ghost, verus_spec(takes => ensures followup_revive_rule(target, image, requested, takes)))]
pub fn revive_takes_followup(target: Option<&str>, image: &str, requested: bool) -> bool {
    match target {
        Some(target) => target != image && requested,
        None => true,
    }
}

/// Rule — Only a runtime with a generation above zero can be paused.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures pausable_generation_rule(provisioned, generation)))]
pub fn pausable_generation(provisioned: Option<u64>) -> Option<u64> {
    match provisioned {
        Some(generation) if generation > 0 => Some(generation),
        _ => None,
    }
}

/// Rule — A Revive takes the generation after the highest one that the row or the Sandbox names, with no wraparound.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures following_generation_rule(used, high_water, next)))]
pub fn following_generation(used: u64, high_water: u64) -> Option<u64> {
    let highest = if used > high_water { used } else { high_water };
    highest.checked_add(1)
}

/// Rule — A stored number advances by exactly these steps, with no wraparound.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures number_after_rule(last, steps, next)))]
pub fn number_after(last: u64, steps: u64) -> Option<u64> {
    last.checked_add(steps)
}

/// What a new log entry of a parked Agent records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkedEntry {
    TurnInterrupted,
    Other,
}

/// Rule — The first interruption among the new entries ends the running turn. Every entry before it is another one.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures interruption_position_rule(entries@, position)))]
pub fn interruption_position(entries: &[ParkedEntry]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(),
            forall |i: int| 0 <= i < index ==> !((#[trigger] entries@[i]) is TurnInterrupted),
        decreases entries.len() - index
    ))]
    while index < entries.len() {
        if matches!(entries[index], ParkedEntry::TurnInterrupted) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — Every reason of a Pause keeps its stored text.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures stored_pause_cause_rule(reason, text@)))]
pub fn stored_pause_cause(reason: PauseReason) -> &'static str {
    match reason {
        PauseReason::Manual => "manual",
        PauseReason::PrepaidFunding => "prepaid_funding",
        PauseReason::Inactivity => "inactivity",
        PauseReason::SpendStop => "spend_stop",
        PauseReason::CreditStop => "credit_stop",
    }
}

/// Rule — A waiting Pause must be able to park every Agent in its cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures quiet_cohort_rule(agents@, accepted)))]
pub fn pause_accepts_cohort<T, R>(agents: &[(AgentStatus, AgentActivity<T, R>)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall |i: int| 0 <= i < index ==> quiet_member(#[trigger] agents@[i]),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        let (status, activity) = &agents[index];
        if !pause_accepts_agent(*status, activity) {
            return false;
        }
        index += 1;
    }
    true
}
