//! Desktop reachability, current generation and process observation.

use crate::desktop_process_identity::desktop_generation_active;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopState {
    Starting,
    Ready,
    Restarting,
    Failed,
}

impl DesktopState {
    // formal: no decision — Give each status variant its stable wire label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Restarting => "restarting",
            Self::Failed => "failed",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyState<T> {
    Starting,
    Ready(T),
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedState<T> {
    Starting,
    Ready(T),
    Restarting,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DesktopUnavailable {
    pub retryable: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures desktop_legacy_status_rule(state, invalidation, exited, status)))]
pub fn desktop_legacy_status<T>(
    state: &LegacyState<T>,
    invalidation: Option<Result<bool, ()>>,
    exited: bool,
) -> DesktopState {
    match state {
        LegacyState::Starting => DesktopState::Starting,
        LegacyState::Ready(_) if desktop_legacy_ready(invalidation, exited) => DesktopState::Ready,
        _ => DesktopState::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures desktop_legacy_generation_rule(state, invalidation, exited, generation)))]
pub fn desktop_legacy_generation<'a, T>(
    state: &'a LegacyState<T>,
    invalidation: Option<Result<bool, ()>>,
    exited: bool,
) -> Result<&'a T, DesktopUnavailable> {
    match state {
        LegacyState::Ready(generation) if desktop_legacy_ready(invalidation, exited) => {
            Ok(generation)
        }
        LegacyState::Starting => Err(DesktopUnavailable { retryable: true }),
        _ => Err(DesktopUnavailable { retryable: false }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures desktop_supervised_status_rule(state, invalidation, status)))]
pub fn desktop_supervised_status<T>(
    state: &SupervisedState<T>,
    invalidation: Option<Result<bool, ()>>,
) -> DesktopState {
    match state {
        SupervisedState::Starting => DesktopState::Starting,
        SupervisedState::Ready(_) if desktop_generation_active(invalidation) => DesktopState::Ready,
        SupervisedState::Ready(_) | SupervisedState::Restarting => DesktopState::Restarting,
        SupervisedState::Failed => DesktopState::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures desktop_supervised_generation_rule(state, invalidation, generation)))]
pub fn desktop_supervised_generation<'a, T>(
    state: &'a SupervisedState<T>,
    invalidation: Option<Result<bool, ()>>,
) -> Result<&'a T, DesktopUnavailable> {
    match state {
        SupervisedState::Ready(generation) if desktop_generation_active(invalidation) => {
            Ok(generation)
        }
        SupervisedState::Failed => Err(DesktopUnavailable { retryable: false }),
        _ => Err(DesktopUnavailable { retryable: true }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures desktop_observe_legacy_child_rule(watch, eligible)))]
pub fn desktop_observe_legacy_child<T>(watch: &Option<T>) -> bool {
    watch.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures desktop_legacy_ready_rule(invalidation, exited, ready)))]
pub fn desktop_legacy_ready(invalidation: Option<Result<bool, ()>>, exited: bool) -> bool {
    desktop_generation_active(invalidation) && !exited
}

#[cfg_attr(verus_keep_ghost, verus_spec(exited => ensures desktop_child_exited_rule(observed, exited)))]
pub fn desktop_child_exited(observed: Option<bool>) -> bool {
    match observed {
        Some(exited) => exited,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopInvalidation<T> {
    Watch(T),
    Pending,
}

#[cfg_attr(verus_keep_ghost, verus_spec(watcher => ensures desktop_invalidation_rule(invalidation, watcher)))]
pub fn desktop_invalidation<T>(invalidation: Option<T>) -> DesktopInvalidation<T> {
    match invalidation {
        Some(signal) => DesktopInvalidation::Watch(signal),
        None => DesktopInvalidation::Pending,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopLaunchMonitor {
    ReadShutdown,
    ReadState,
    Start,
    Ignore,
}

#[cfg_attr(verus_keep_ghost, verus_spec(monitor => ensures desktop_legacy_launch_rule(task, shutdown, state, monitor)))]
pub fn desktop_legacy_launch<T, G>(
    task: &Option<T>,
    shutdown: Option<bool>,
    state: Option<&LegacyState<G>>,
) -> DesktopLaunchMonitor {
    if task.is_some() {
        return DesktopLaunchMonitor::Ignore;
    }
    match (shutdown, state) {
        (None, _) => DesktopLaunchMonitor::ReadShutdown,
        (Some(false), None) => DesktopLaunchMonitor::ReadState,
        (Some(false), Some(LegacyState::Starting)) => DesktopLaunchMonitor::Start,
        _ => DesktopLaunchMonitor::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(claimed => ensures desktop_spawn_claim_rule(observed, claimed)))]
pub fn desktop_spawn_claim<S, E>(observed: Result<S, E>) -> bool {
    observed.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_spec(group => ensures desktop_mode_rule(supported, enabled, group)))]
pub fn desktop_mode(supported: bool, enabled: bool) -> bool {
    supported && enabled
}

#[cfg_attr(verus_keep_ghost, verus_spec(spawned => ensures desktop_start_error_rule(observed, spawned)))]
pub fn desktop_start_error<T, E>(observed: Result<T, E>) -> Result<T, (&'static str, E)> {
    match observed {
        Ok(value) => Ok(value),
        Err(error) => Err(("desktop_start_failed", error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admit => ensures desktop_pre_exec_rule(status, admit)))]
pub fn desktop_pre_exec(status: i32) -> bool {
    status != -1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopSpawnTransition {
    Claim,
    Release,
    Close,
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures desktop_spawn_transition_rule(transition, write)))]
pub fn desktop_spawn_transition(transition: DesktopSpawnTransition) -> (Option<u8>, u8) {
    match transition {
        DesktopSpawnTransition::Claim => (Some(0), 1),
        DesktopSpawnTransition::Release => (Some(1), 0),
        DesktopSpawnTransition::Close => (None, 2),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures desktop_next_attempt_rule(attempt, delay)))]
pub fn desktop_next_attempt(attempt: u64) -> u64 {
    if attempt == u64::MAX {
        attempt
    } else {
        attempt + 1
    }
}
