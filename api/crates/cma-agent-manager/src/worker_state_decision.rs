//! Worker identity, availability and phase changes over sampled values.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worker_state_decision_spec.rs");

// Rule — A newly supervised worker's first retry starts with a one-second backoff.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures worker_initial_backoff_rule(delay)))]
pub fn worker_initial_backoff() -> u64 {
    1
}

// Rule — Keep the ordered worker inventory and the exact readiness obligations.
#[cfg_attr(verus_keep_ghost, verus_spec(catalog => ensures worker_catalog_rule(catalog@)))]
pub fn worker_catalog() -> [(&'static str, bool); 14] {
    [
        ("launches", true),
        ("agent_commands", true),
        ("sandbox_commands", true),
        ("agents", true),
        ("sandboxes", true),
        ("sandbox_retirement_wakes", false),
        ("outbox", false),
        ("runtime_switch_refresh", false),
        ("runtime_switch_activity", false),
        ("workspaces", true),
        ("sandbox_reconciliation", true),
        ("agent_capacity_recovery", true),
        ("agent_stale_turn_reconciliation", false),
        ("agent_turn_timeout", true),
    ]
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerStop {
    Shutdown,
    Stall,
}

// Rule — Preserve the exit label of the scheduler return, caught panic, shutdown signal or watchdog stall.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures worker_exit_label_rule(observation, label)))]
pub fn worker_exit_label<E>(observation: Result<&Result<(), E>, WorkerStop>) -> &'static str {
    match observation {
        Ok(Ok(())) => "exit",
        Ok(Err(_)) => "panic",
        Err(WorkerStop::Shutdown) => "shutdown",
        Err(WorkerStop::Stall) => "stall",
    }
}

use crate::restart::{failure_within_restart_window, restart_backoff, restart_delay, worker_stall_plan};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WATCH_INTERVAL_SECONDS: u64 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOOP_GRACE_SECONDS: u64 = 5;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DISCOVERY_DEADLINE_SECONDS: u64 = 5;

// Rule — Select the first exact worker name from the registry.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures worker_index_rule(workers@, name, index)))]
pub fn first_worker_index<T>(workers: &[(&str, T)], name: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= workers.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] workers@[i]).0@ != name@,
        decreases workers.len() - index,
    ))]
    while index < workers.len() {
        if workers[index].0 == name {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerPhase<T> {
    pub status: &'static str,
    pub phase: &'static str,
    pub waiting: &'static str,
    pub wake: Option<T>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerUpdate<T> {
    pub next: WorkerPhase<T>,
    pub phase_started: T,
    pub changed_status: bool,
    pub available: bool,
}

// Rule — Publish the requested state. Reset phase time only when its phase or wait reason changes.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures worker_update_rule(previous, requested, started, now, update)))]
pub fn worker_update<T: Copy>(
    previous: &WorkerPhase<T>,
    requested: WorkerPhase<T>,
    started: T,
    now: T,
) -> WorkerUpdate<T> {
    let phase_changed = previous.phase != requested.phase || previous.waiting != requested.waiting;
    WorkerUpdate {
        changed_status: previous.status != requested.status,
        available: requested.status == "running",
        next: requested,
        phase_started: if phase_changed { now } else { started },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerRestart<T> {
    pub phase: WorkerPhase<T>,
    pub phase_started: T,
    pub last_activity: Option<T>,
    pub observed_turn: bool,
}

// Rule — Begin unfenced startup state at one sample without inheriting a prior turn or activity.
#[cfg_attr(verus_keep_ghost, verus_spec(restart => ensures worker_restart_rule(now, restart)))]
pub fn worker_restart<T: Copy>(now: T) -> WorkerRestart<T> {
    WorkerRestart {
        phase: WorkerPhase {
            status: "starting",
            phase: "starting",
            waiting: "startup",
            wake: Some(now),
        },
        phase_started: now,
        last_activity: None,
        observed_turn: false,
    }
}

// Rule — Check deadline equality and report availability from the resulting status.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures worker_watch_rule(status, wake_age, discovery_age, plan),
))]
pub fn worker_watch(
    status: &'static str,
    wake_age: Option<u128>,
    discovery_age: Option<u128>,
) -> (Option<&'static str>, bool, bool) {
    let grace = LOOP_GRACE_SECONDS as u128 * 1_000_000_000;
    let discovery_limit = (DISCOVERY_DEADLINE_SECONDS + WATCH_INTERVAL_SECONDS) as u128 * 1_000_000_000;
    let delayed = matches!(wake_age, Some(age) if age >= grace);
    let discovery_expired = matches!(discovery_age, Some(age) if age >= discovery_limit);
    let (next, restart) = worker_stall_plan(status, delayed, discovery_expired);
    (next, restart, next.unwrap_or(status) == "running")
}

// Rule — Shutdown takes precedence when requested or when the watch sender is closed.
#[cfg_attr(verus_keep_ghost, verus_spec(stop => ensures supervisor_shutdown_rule(requested, closed, stop)))]
pub fn supervisor_shutdown(requested: bool, closed: bool) -> bool {
    requested || closed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerRetry<T> {
    pub failures: Vec<T>,
    pub backoff: u64,
    pub status: &'static str,
    pub delay_seconds: u64,
}

// Rule — Keep recent failures in order. Reset backoff from the prior count and delay from the new count.
#[cfg_attr(verus_keep_ghost, verus_spec(retry =>
    ensures worker_retry_rule(observed@, now, previous_backoff, retry),
))]
pub fn worker_retry<T: Copy>(
    observed: &[(T, u128)],
    now: T,
    previous_backoff: u64,
) -> WorkerRetry<T> {
    let mut failures = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            failures@ == retained_worker_failures(observed@.take(index as int)),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let (failure, age) = observed[index];
        if failure_within_restart_window(age) {
            failures.push(failure);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = observed@.take(index as int);
            assert(observed@.take(index + 1) =~= prefix.push((failure, age)));
            reveal_with_fuel(retained_worker_failures, 2);
            assert(observed@.take(index + 1).drop_last() =~= prefix);
            assert(observed@.take(index + 1).last() == (failure, age));
            assert(failures@ == retained_worker_failures(observed@.take(index + 1)));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(observed@.take(index as int) =~= observed@); }
    let backoff = restart_backoff(failures.len(), previous_backoff);
    failures.push(now);
    let (status, delay_seconds) = restart_delay(failures.len(), backoff);
    WorkerRetry { failures, backoff, status, delay_seconds }
}
