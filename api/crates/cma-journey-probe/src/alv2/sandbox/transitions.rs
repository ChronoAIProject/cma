use super::{check_rollback, require, Elapsed, Evaluation, Finding, Rollback, TimeWindow};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const HOME_CAPACITY_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const REVIVE_LIMIT: Duration = Duration::from_millis(super::REVIVE_LIMIT_MS);
const UPDATE_LIMIT: Duration = Duration::from_secs(120);
const FALLBACK_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug)]
pub struct Home<'a> {
    pub pvc: &'a str,
    pub bound: bool,
    pub capacity_bytes: u64,
    pub access_mode: &'a str,
}

impl Home<'_> {
    fn check_retained(self, original: &str) -> Evaluation {
        require(self.pvc == original, "original_pvc_retained")?;
        require(
            self.bound && self.capacity_bytes == HOME_CAPACITY_BYTES && self.access_mode == "RWOP",
            "original_pvc_bound_64gib_rwop",
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SandboxState {
    Active,
    Paused,
}

#[derive(Debug)]
pub struct Pause<'a> {
    pub eligible_children: BTreeSet<&'a str>,
    pub paused_children: BTreeSet<&'a str>,
    pub original_compute: BTreeSet<&'a str>,
    pub settled_owned_compute: BTreeSet<&'a str>,
    pub original_pvc: &'a str,
    pub settled_home: Home<'a>,
    pub state: SandboxState,
    pub idle_eligible: Option<TimeWindow>,
    pub admitted_at: TimeWindow,
    pub e2e: Duration,
}

pub fn check_pause(observation: &Pause<'_>, idle: bool, designated_fault: bool) -> Evaluation {
    require(
        observation.eligible_children.len() == 3
            && observation.eligible_children == observation.paused_children,
        "all_three_eligible_children_paused",
    )?;
    require(observation.state == SandboxState::Paused, "sandbox_paused")?;
    require(
        !observation.original_compute.is_empty() && observation.settled_owned_compute.is_empty(),
        "pause_original_compute_absent",
    )?;
    observation
        .settled_home
        .check_retained(observation.original_pvc)?;
    if idle {
        observation
            .idle_eligible
            .ok_or(Finding::Blocked("idle_eligibility"))?
            .before(
                observation.admitted_at,
                false,
                "idle_eligibility_before_admission",
            )?;
    }
    let upper = Duration::from_secs(if designated_fault { 4 } else { 30 });
    require(observation.e2e <= upper, "pause_e2e")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildOutcome<'a> {
    Ready { session: &'a str },
    Failed,
}

#[derive(Debug)]
pub struct Revive<'a> {
    pub original_image: &'a str,
    pub released_default: &'a str,
    pub launched_image: &'a str,
    pub original_pvc: &'a str,
    pub settled_home: Home<'a>,
    pub before_data: RetainedData<'a>,
    pub after_data: RetainedData<'a>,
    pub original_sessions: BTreeMap<&'a str, &'a str>,
    pub child_outcomes: BTreeMap<&'a str, ChildOutcome<'a>>,
    pub state: SandboxState,
    pub e2e: Duration,
}

pub fn check_revive(
    observation: &Revive<'_>,
    changed_default: bool,
    invalid_child: Option<&str>,
) -> Evaluation {
    require(
        observation.launched_image == observation.original_image
            && (!changed_default || observation.released_default != observation.original_image),
        "revive_uses_original_image",
    )?;
    observation
        .settled_home
        .check_retained(observation.original_pvc)?;
    require(
        observation.before_data == observation.after_data,
        "revive_data_and_history",
    )?;
    require(
        observation.state == SandboxState::Active,
        "revived_sandbox_active",
    )?;
    require(
        observation.original_sessions.len() == 3
            && observation.child_outcomes.len() == observation.original_sessions.len()
            && invalid_child.is_none_or(|child| observation.original_sessions.contains_key(child)),
        "revive_exact_child_scope",
    )?;
    for (&child, &session) in &observation.original_sessions {
        let expected = if Some(child) == invalid_child {
            ChildOutcome::Failed
        } else {
            ChildOutcome::Ready { session }
        };
        require(
            observation.child_outcomes.get(child) == Some(&expected),
            "revive_child_session",
        )?;
    }
    require(observation.e2e <= REVIVE_LIMIT, "revive_e2e")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedData<'a> {
    pub data: &'a str,
    pub history: &'a str,
}

#[derive(Debug)]
pub struct ReviveTimeout<'a> {
    pub original_deadline: Duration,
    pub entered_since_admission: Elapsed,
    pub rollback: Rollback<'a>,
    pub original_pvc: &'a str,
    pub settled_home: Home<'a>,
    pub before_data: RetainedData<'a>,
    pub after_data: RetainedData<'a>,
    pub state: SandboxState,
    pub partial_pods: BTreeSet<&'a str>,
    pub partial_claims: BTreeSet<&'a str>,
    pub retry_admissible: bool,
    pub queued_command: Option<&'a str>,
    pub failed_command: Option<&'a str>,
    pub full_e2e: Duration,
}

pub fn check_revive_timeout(
    observation: &ReviveTimeout<'_>,
    message_triggered: bool,
) -> Evaluation {
    require(
        observation.original_deadline == REVIVE_LIMIT,
        "revive_original_deadline",
    )?;
    require(
        observation.entered_since_admission.lower >= REVIVE_LIMIT
            && observation.entered_since_admission.lower
                <= observation.entered_since_admission.upper
            && observation.full_e2e >= observation.entered_since_admission.upper,
        "revive_timeout_boundaries",
    )?;
    check_rollback(&observation.rollback)?;
    observation
        .settled_home
        .check_retained(observation.original_pvc)?;
    require(
        observation.before_data == observation.after_data
            && observation.state == SandboxState::Paused
            && observation.partial_pods.is_empty()
            && observation.partial_claims.is_empty(),
        "revive_rollback_preserves_paused_home",
    )?;
    require(observation.retry_admissible, "revive_retry_admissible")?;
    if message_triggered {
        let command = observation
            .queued_command
            .ok_or(Finding::Blocked("parked_command"))?;
        let failed = observation
            .failed_command
            .ok_or(Finding::Blocked("parked_command_settlement"))?;
        require(failed == command, "parked_command_explicit_failure")?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct ReviveStage<'a> {
    pub operation: &'a str,
    pub image: &'a str,
    pub active_at: TimeWindow,
    pub elapsed: Duration,
}

#[derive(Clone, Copy, Debug)]
pub struct UpdateStage<'a> {
    pub operation: &'a str,
    pub admitted_at: TimeWindow,
    pub rollback_image: &'a str,
    pub target: &'a str,
    pub elapsed: Duration,
}

#[derive(Clone, Copy, Debug)]
pub struct UpdateFallback<'a> {
    pub rejected_target_absent_at: TimeWindow,
    pub original_launch_at: TimeWindow,
    pub original_leg: Duration,
    pub exact_target_pod_absent: bool,
    pub notice_observed: bool,
    pub rollback: Option<Rollback<'a>>,
}

#[derive(Debug)]
pub struct Update<'a> {
    pub original_image: &'a str,
    pub final_image: &'a str,
    pub original_pvc: &'a str,
    pub settled_home: Home<'a>,
    pub before_data: RetainedData<'a>,
    pub after_data: RetainedData<'a>,
    pub state: SandboxState,
    pub followup_intent_cleared: bool,
    pub revive: Option<ReviveStage<'a>>,
    pub update: UpdateStage<'a>,
    pub fallback: Option<UpdateFallback<'a>>,
    pub full_e2e: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateOutcome {
    TargetActive,
    OriginalActive,
    FallbackPaused,
}

pub fn check_update(
    observation: &Update<'_>,
    paused: bool,
    expected: UpdateOutcome,
    compound_cap_resolved: bool,
) -> Evaluation {
    require(
        observation.before_data == observation.after_data,
        "update_data_and_history",
    )?;
    observation
        .settled_home
        .check_retained(observation.original_pvc)?;
    require(
        observation.update.rollback_image == observation.original_image
            && observation.update.target != observation.original_image,
        "update_rollback_anchor",
    )?;
    if paused {
        let revive = observation
            .revive
            .ok_or(Finding::Blocked("update_revive_stage"))?;
        require(
            revive.operation != observation.update.operation
                && revive.image == observation.original_image
                && revive.elapsed <= REVIVE_LIMIT
                && observation.followup_intent_cleared,
            "paused_update_distinct_original_revive",
        )?;
        revive.active_at.before(
            observation.update.admitted_at,
            false,
            "revive_before_update",
        )?;
    } else {
        require(observation.revive.is_none(), "active_update_stage")?;
    }
    require(observation.update.elapsed <= UPDATE_LIMIT, "update_leg_cap")?;

    let expected_state = match expected {
        UpdateOutcome::TargetActive => {
            require(
                observation.fallback.is_none()
                    && observation.final_image == observation.update.target,
                "update_target_image",
            )?;
            SandboxState::Active
        }
        UpdateOutcome::OriginalActive | UpdateOutcome::FallbackPaused => {
            let fallback = observation
                .fallback
                .ok_or(Finding::Blocked("update_fallback"))?;
            require(
                fallback.exact_target_pod_absent
                    && fallback.notice_observed
                    && fallback.original_leg <= FALLBACK_LIMIT
                    && observation.final_image == observation.original_image,
                "update_original_image_fallback",
            )?;
            fallback.rejected_target_absent_at.before(
                fallback.original_launch_at,
                false,
                "bad_target_absent_before_original_launch",
            )?;
            if expected == UpdateOutcome::FallbackPaused {
                check_rollback(
                    &fallback
                        .rollback
                        .ok_or(Finding::Blocked("update_fallback_rollback"))?,
                )?;
                SandboxState::Paused
            } else {
                SandboxState::Active
            }
        }
    };
    require(observation.state == expected_state, "update_terminal_state")?;
    let transition_elapsed = observation.update.elapsed.saturating_add(
        observation
            .revive
            .map_or(Duration::ZERO, |revive| revive.elapsed),
    );
    require(
        observation.full_e2e >= transition_elapsed
            && observation
                .fallback
                .is_none_or(|fallback| observation.full_e2e >= fallback.original_leg),
        "update_total_covers_all_legs",
    )?;

    let compound = paused || expected == UpdateOutcome::FallbackPaused;
    if observation.full_e2e > UPDATE_LIMIT && compound && !compound_cap_resolved {
        return Err(Finding::Blocked("update_compound_cap_interpretation"));
    }
    require(
        observation.full_e2e <= UPDATE_LIMIT,
        "update_strict_total_cap",
    )
}

pub fn check_paused_update_first_timeout(
    observation: &ReviveTimeout<'_>,
    followup_intent_cleared: bool,
    target_attempts: u64,
) -> Evaluation {
    check_revive_timeout(observation, false)?;
    require(
        followup_intent_cleared && target_attempts == 0,
        "update_first_timeout_clears_followup",
    )
}
