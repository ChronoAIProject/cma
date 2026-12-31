//! Decisions around custody of a desktop generation during start and shutdown.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopEnd<E> {
    Exit,
    StartupTimeout,
    Shutdown,
    Uncertain(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures desktop_end_observed_rule(observation, end)))]
pub fn desktop_end_observed<E>(observation: Result<(), E>) -> DesktopEnd<E> {
    match observation {
        Ok(()) => DesktopEnd::Exit,
        Err(error) => DesktopEnd::Uncertain(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures desktop_restart_failure_rule(end, counted)))]
pub fn desktop_restart_failure<E>(end: &DesktopEnd<E>) -> bool {
    matches!(end, DesktopEnd::Exit | DesktopEnd::StartupTimeout)
}

#[cfg_attr(verus_keep_ghost, verus_spec(restarting => ensures desktop_restart_visibility_rule(end, delay, restarting)))]
pub fn desktop_restart_visibility<E, D>(end: &DesktopEnd<E>, delay: &Option<D>) -> bool {
    delay.is_some() || matches!(end, DesktopEnd::Shutdown)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopCleanup<'a, E> {
    ConfirmReaped { wait_for_stop: bool },
    Fence(&'a E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_cleanup_rule(end, step)))]
pub fn desktop_cleanup<E>(end: &DesktopEnd<E>) -> DesktopCleanup<'_, E> {
    match end {
        DesktopEnd::Exit => DesktopCleanup::ConfirmReaped {
            wait_for_stop: false,
        },
        DesktopEnd::Uncertain(error) => DesktopCleanup::Fence(error),
        _ => DesktopCleanup::ConfirmReaped {
            wait_for_stop: true,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopStartOutcome<T, E> {
    Started(T),
    Stopped,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_start_outcome_rule(observed, step)))]
pub fn desktop_start_outcome<T, E>(observed: Result<Option<T>, E>) -> DesktopStartOutcome<T, E> {
    match observed {
        Ok(Some(process)) => DesktopStartOutcome::Started(process),
        Ok(None) => DesktopStartOutcome::Stopped,
        Err(error) => DesktopStartOutcome::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopLaunchOwner<T> {
    Starting,
    Running(T),
    Stopped,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures desktop_launch_owner_rule(owner, allowed)))]
pub fn desktop_launch_owner<T>(owner: &DesktopLaunchOwner<T>) -> bool {
    matches!(owner, DesktopLaunchOwner::Starting)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures desktop_ready_deadline_rule(value, remaining, ready)))]
pub fn desktop_ready_deadline<T>(value: T, remaining: Option<u128>) -> Option<T> {
    if crate::desktop_admission::desktop_deadline_current(remaining) {
        Some(value)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures desktop_publish_generation_rule(shutdown, allowed)))]
pub fn desktop_publish_generation(shutdown: bool) -> bool {
    !shutdown
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopReapStep {
    Retry,
    ObserveAgain,
    Complete,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_reap_step_rule(status, error, no_child, interrupted, step)))]
pub fn desktop_reap_step(
    status: i32,
    error: Option<i32>,
    no_child: i32,
    interrupted: i32,
) -> DesktopReapStep {
    if status > 0 {
        return DesktopReapStep::Retry;
    }
    if status == 0 {
        return DesktopReapStep::ObserveAgain;
    }
    if error == Some(no_child) {
        DesktopReapStep::Complete
    } else if error == Some(interrupted) {
        DesktopReapStep::Retry
    } else {
        DesktopReapStep::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures desktop_descendant_rule(guardian, observed, parent, state, target)))]
pub fn desktop_descendant_target(
    guardian: i32,
    observed: i32,
    parent: i32,
    state: char,
) -> Option<i32> {
    if parent == guardian && !matches!(state, 'Z' | 'X') {
        Some(observed)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures desktop_signal_error_rule(status, errno, missing, failed)))]
pub fn desktop_signal_error(status: i32, errno: Option<i32>, missing: i32) -> bool {
    status == -1 && errno != Some(missing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopDropStep {
    CloseGuardian,
    Signal(i32),
    Release,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_drop_target_rule(supervised, current, step)))]
pub fn desktop_drop_target(supervised: bool, current: Option<u32>) -> DesktopDropStep {
    use crate::desktop_process_identity::{desktop_group_target, desktop_managed_pid};
    if supervised {
        return DesktopDropStep::CloseGuardian;
    }
    match current {
        Some(pid) => match desktop_managed_pid(pid) {
            Some(signed) => match desktop_group_target(signed) {
                Some(group) => DesktopDropStep::Signal(group),
                None => DesktopDropStep::Release,
            },
            None => DesktopDropStep::Release,
        },
        None => DesktopDropStep::Release,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(events => ensures desktop_cleanup_events_rule(stopped, stop, reaped, events)))]
pub fn desktop_cleanup_events(stopped: bool, stop: u8, reaped: u8) -> (Option<u8>, u8) {
    (if stopped { None } else { Some(stop) }, reaped)
}

#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures desktop_guardian_success_rule(observed, terminal)))]
pub fn desktop_guardian_success(observed: Option<i32>) -> bool {
    observed == Some(0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopRetryWake {
    Stopped,
    Elapsed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures desktop_retry_ready_rule(wake, active)))]
pub fn desktop_retry_ready(wake: DesktopRetryWake) -> bool {
    matches!(wake, DesktopRetryWake::Elapsed)
}
