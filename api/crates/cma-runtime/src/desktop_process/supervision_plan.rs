//! Owner and recovery decisions for a supervised desktop generation.

use crate::desktop_lifecycle::{desktop_launch_owner, DesktopEnd, DesktopLaunchOwner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("supervision_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedStart {
    ObserveShutdown,
    Start,
    Ignore,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures supervised_start_rule(owner, shutdown, action)))]
pub fn supervised_start<T>(
    owner: &DesktopLaunchOwner<T>,
    shutdown: Option<bool>,
) -> SupervisedStart {
    if !desktop_launch_owner(owner) {
        return SupervisedStart::Ignore;
    }
    match shutdown {
        None => SupervisedStart::ObserveShutdown,
        Some(false) => SupervisedStart::Start,
        Some(true) => SupervisedStart::Ignore,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(task => ensures supervised_initial_gate_rule(shutdown, gate, task)))]
pub fn supervised_initial_gate<T>(shutdown: bool, gate: T) -> Option<T> {
    if shutdown {
        None
    } else {
        Some(gate)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedShutdownStep {
    Join,
    Stop,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures supervised_shutdown_rule(owner, action)))]
pub fn supervised_shutdown<T>(owner: &DesktopLaunchOwner<T>) -> SupervisedShutdownStep {
    match owner {
        DesktopLaunchOwner::Running(_) => SupervisedShutdownStep::Join,
        _ => SupervisedShutdownStep::Stop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedCleanup<E, D> {
    Fence(E),
    Done,
    Exited(Option<D>),
    TimedOut(Option<D>),
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures supervised_cleanup_result_rule(end, result, delay, action)))]
pub fn supervised_cleanup_result<E, D>(
    end: DesktopEnd<E>,
    result: Result<(), E>,
    delay: Option<D>,
) -> SupervisedCleanup<E, D> {
    if let Err(error) = result {
        return SupervisedCleanup::Fence(error);
    }
    match end {
        DesktopEnd::Shutdown => SupervisedCleanup::Done,
        DesktopEnd::Exit => SupervisedCleanup::Exited(delay),
        DesktopEnd::StartupTimeout => SupervisedCleanup::TimedOut(delay),
        DesktopEnd::Uncertain(_) => SupervisedCleanup::Unconfirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedRetry<D> {
    Delay(D),
    Exhausted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures supervised_retry_budget_rule(delay, retry)))]
pub fn supervised_retry_budget<D>(delay: Option<D>) -> SupervisedRetry<D> {
    match delay {
        Some(delay) => SupervisedRetry::Delay(delay),
        None => SupervisedRetry::Exhausted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedProbe<T> {
    ConfirmDeadline(T),
    Wait(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures supervised_probe_rule(observed, action)))]
pub fn supervised_probe<T, E>(observed: Result<T, E>) -> SupervisedProbe<T> {
    match observed {
        Ok(listener) => SupervisedProbe::ConfirmDeadline(listener),
        Err(_) => SupervisedProbe::Wait(100),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SupervisedReadiness<T, E, B> {
    pub retained: Option<B>,
    pub result: Result<T, DesktopEnd<E>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(readiness => ensures supervised_retention_rule(result, backend, readiness)))]
pub fn supervised_retention<T, E, B>(
    result: Result<T, DesktopEnd<E>>,
    backend: Option<B>,
) -> SupervisedReadiness<T, E, B> {
    SupervisedReadiness {
        retained: backend,
        result,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures supervised_startup_refusal_rule(end, label)))]
pub fn supervised_startup_refusal<E>(end: &DesktopEnd<E>) -> Option<&'static str> {
    match end {
        DesktopEnd::Exit => Some("launcher_exit"),
        DesktopEnd::StartupTimeout => Some("deadline"),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures supervised_first_generation_rule(attempt, first)))]
pub fn supervised_first_generation(attempt: u64) -> bool {
    attempt == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedPublication<G, C> {
    Show(G),
    Confirm(C),
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures supervised_publication_rule(generation, confirmed, effects)))]
pub fn supervised_publication<G, C>(
    generation: G,
    confirmed: Option<C>,
) -> [SupervisedPublication<G, C>; 2] {
    let next = match confirmed {
        Some(reply) => SupervisedPublication::Confirm(reply),
        None => SupervisedPublication::Complete,
    };
    [SupervisedPublication::Show(generation), next]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedStartupWake<T, E> {
    Shutdown,
    Launcher(Result<(), E>),
    Deadline,
    Ready(Result<T, DesktopEnd<E>>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures supervised_startup_wake_rule(wake, effect)))]
pub fn supervised_startup_wake<T, E>(
    wake: SupervisedStartupWake<T, E>,
) -> Result<T, DesktopEnd<E>> {
    match wake {
        SupervisedStartupWake::Shutdown => Err(DesktopEnd::Shutdown),
        SupervisedStartupWake::Launcher(result) => {
            Err(crate::desktop_lifecycle::desktop_end_observed(result))
        }
        SupervisedStartupWake::Deadline => Err(DesktopEnd::StartupTimeout),
        SupervisedStartupWake::Ready(readiness) => readiness,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedActiveWake<E> {
    Shutdown,
    Launcher(Result<(), E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures supervised_active_wake_rule(wake, end)))]
pub fn supervised_active_wake<E>(wake: SupervisedActiveWake<E>) -> DesktopEnd<E> {
    match wake {
        SupervisedActiveWake::Shutdown => DesktopEnd::Shutdown,
        SupervisedActiveWake::Launcher(result) => {
            crate::desktop_lifecycle::desktop_end_observed(result)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures supervised_retry_wait_rule(shutdown, wait)))]
pub fn supervised_retry_wait(shutdown: bool) -> bool {
    !shutdown
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirm => ensures supervised_probe_deadline_rule(remaining, confirm)))]
pub fn supervised_probe_deadline(remaining: Option<u128>) -> bool {
    crate::desktop_admission::desktop_deadline_current(remaining)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisedFenceEffect<E> {
    MarkFailed,
    Report(E),
    Fence,
    AwaitShutdown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures supervised_fence_effects_rule(error, effects)))]
pub fn supervised_fence_effects<E>(error: E) -> [SupervisedFenceEffect<E>; 4] {
    [
        SupervisedFenceEffect::MarkFailed,
        SupervisedFenceEffect::Report(error),
        SupervisedFenceEffect::Fence,
        SupervisedFenceEffect::AwaitShutdown,
    ]
}
