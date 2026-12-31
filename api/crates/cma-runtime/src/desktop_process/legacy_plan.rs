//! Launch, readiness and release decisions for a retained desktop generation.

use crate::desktop_guardian_plan::{DESKTOP_GENERATION_DIR_ENV, DESKTOP_TOKEN_FILE_ENV};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_LAUNCHER: &str = "/usr/local/bin/cma-desktop-session";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_PROBE_MILLIS: u64 = 100;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct LegacyLaunch {
    pub executable: &'static str,
    pub remove: [&'static str; 2],
    pub kill_on_drop: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(launch => ensures desktop_legacy_command_rule(launch)))]
pub fn desktop_legacy_command() -> LegacyLaunch {
    LegacyLaunch {
        executable: DESKTOP_LAUNCHER,
        remove: [DESKTOP_GENERATION_DIR_ENV, DESKTOP_TOKEN_FILE_ENV],
        kill_on_drop: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures desktop_spawn_token_rule(token, binding)))]
pub fn desktop_spawn_token(token: &str) -> (&'static str, &str) {
    ("CMA_DESKTOP_TOKEN", token)
}

#[cfg_attr(verus_keep_ghost, verus_spec(launch => ensures desktop_spawn_permit_rule(claim, kills_on_drop, launch)))]
pub fn desktop_spawn_permit<T>(claim: Option<T>, kills_on_drop: bool) -> Option<(T, bool)> {
    match claim {
        Some(permit) => Some((permit, kills_on_drop)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures desktop_observed_invalidation_rule(observed, status)))]
pub fn desktop_observed_invalidation<E>(
    observed: Option<Result<bool, E>>,
) -> Option<Result<bool, ()>> {
    match observed {
        None => None,
        Some(Ok(changed)) => Some(Ok(changed)),
        Some(Err(_)) => Some(Err(())),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyProbe {
    Exited,
    Connect,
    Wait(u64),
    Confirm,
    Ready,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures legacy_probe_step_rule(exited, connected, after_connect, action)))]
pub fn legacy_probe_step(
    exited: bool,
    connected: Option<bool>,
    after_connect: Option<bool>,
) -> LegacyProbe {
    if exited {
        return LegacyProbe::Exited;
    }
    match connected {
        None => LegacyProbe::Connect,
        Some(false) => LegacyProbe::Wait(LEGACY_PROBE_MILLIS),
        Some(true) => match after_connect {
            None => LegacyProbe::Confirm,
            Some(true) => LegacyProbe::Exited,
            Some(false) => LegacyProbe::Ready,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(token => ensures legacy_ready_token_rule(process, fixture, token)))]
pub fn legacy_ready_token<T>(process: Option<T>, fixture: Option<T>) -> Option<T> {
    match process {
        Some(token) => Some(token),
        None => fixture,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyStartup {
    Ready,
    Exited,
    Timeout,
    Shutdown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyStartupAction {
    Publish,
    ReportExit,
    ReportTimeout,
    EndQuietly,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures legacy_startup_action_rule(outcome, action)))]
pub fn legacy_startup_action(outcome: LegacyStartup) -> LegacyStartupAction {
    match outcome {
        LegacyStartup::Ready => LegacyStartupAction::Publish,
        LegacyStartup::Exited => LegacyStartupAction::ReportExit,
        LegacyStartup::Timeout => LegacyStartupAction::ReportTimeout,
        LegacyStartup::Shutdown => LegacyStartupAction::EndQuietly,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyReleaseEffect {
    Fail,
    Release,
    Finish,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures legacy_release_effects_rule(record_failure, effects)))]
pub fn legacy_release_effects(record_failure: bool) -> [LegacyReleaseEffect; 2] {
    if record_failure {
        [LegacyReleaseEffect::Fail, LegacyReleaseEffect::Release]
    } else {
        [LegacyReleaseEffect::Release, LegacyReleaseEffect::Finish]
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyEnd {
    Shutdown,
    Exited,
}

#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures legacy_end_report_rule(end, report)))]
pub fn legacy_end_report(end: LegacyEnd) -> bool {
    matches!(end, LegacyEnd::Exited)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopShutdownEffect {
    CloseLaunch,
    SetShutdown(bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures desktop_shutdown_effects_rule(effects)))]
pub fn desktop_shutdown_effects() -> [DesktopShutdownEffect; 2] {
    [
        DesktopShutdownEffect::CloseLaunch,
        DesktopShutdownEffect::SetShutdown(true),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures legacy_exit_poll_rule(watch_child, observe)))]
pub fn legacy_exit_poll(watch_child: bool) -> Option<u64> {
    if watch_child {
        Some(50)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures desktop_join_error_rule(join, error)))]
pub fn desktop_join_error<T, E>(join: Result<T, E>) -> Option<E> {
    match join {
        Ok(_) => None,
        Err(error) => Some(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures desktop_guardian_unavailable_rule(detail)))]
pub fn desktop_guardian_unavailable() -> &'static str {
    "desktop supervision requires Linux child custody"
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures desktop_invalidation_binding_rule(owner, receiver, bound)))]
pub fn desktop_invalidation_binding<T, R>(owner: T, receiver: R) -> (T, Option<R>) {
    (owner, Some(receiver))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct LegacyInitial<C, P> {
    pub config: Option<C>,
    pub process: Option<P>,
    pub shutdown: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(initial => ensures legacy_initial_rule(config, process, initial)))]
pub fn legacy_initial<C, P>(config: Option<C>, process: Option<P>) -> LegacyInitial<C, P> {
    LegacyInitial {
        config,
        process,
        shutdown: false,
    }
}
