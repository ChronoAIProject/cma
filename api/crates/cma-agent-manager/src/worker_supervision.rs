//! Supervise local scheduling, never infer remote cancellation from local failure.
//!
//! The scheduler's owned state lives outside the unwind boundary. In-flight
//! children, discovery cursors and local deferrals survive a loop restart.
use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{future::BoxFuture, FutureExt};
use serde::Serialize;
use tokio::{sync::watch, task::JoinHandle, time::Instant};
use crate::worker_state_decision::{
    first_worker_index, supervisor_shutdown, worker_restart, worker_retry, worker_update,
    worker_watch, WorkerPhase, DISCOVERY_DEADLINE_SECONDS, LOOP_GRACE_SECONDS, WATCH_INTERVAL_SECONDS,
};

const WATCH_INTERVAL: Duration = Duration::from_secs(WATCH_INTERVAL_SECONDS);
pub const LOOP_GRACE: Duration = Duration::from_secs(LOOP_GRACE_SECONDS);
#[cfg(test)]
const RESTART_WINDOW: Duration = Duration::from_secs(crate::RESTART_WINDOW_SECONDS);
pub const DISCOVERY_DEADLINE: Duration = Duration::from_secs(DISCOVERY_DEADLINE_SECONDS);

#[derive(Clone)]
pub struct Workers(Vec<(&'static str, Activity)>);

impl Workers {
    #[allow(
        clippy::new_without_default,
        reason = "the constructor starts worker clocks"
    )]
    // formal: blocked — Construct the static worker inventory with its original required flags. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    pub fn new() -> Self {
        Self(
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
            .into_iter()
            .map(|(name, required)| (name, Activity::new(name, required)))
            .collect(),
        )
    }
    // formal: core — Require the first_worker_index match and clone the stored activity. | worker_state_decision::first_worker_index
    pub fn get(&self, name: &str) -> Activity {
        let index = first_worker_index(&self.0, name).expect("known worker");
        self.0[index].1.clone()
    }
    // formal: blocked — Read each worker through its lock- and clock-based snapshot. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    pub fn snapshot(&self) -> Vec<Snapshot> {
        self.0.iter().map(|(_, activity)| activity.snapshot()).collect()
    }
}

#[derive(Clone)]
pub struct Activity(Arc<Mutex<State>>);
struct State {
    name: &'static str,
    required: bool,
    status: &'static str,
    phase: &'static str,
    phase_started: Instant,
    last_activity: Option<Instant>,
    expected_wake: Option<Instant>,
    waiting: &'static str,
    discovery_started: Option<Instant>,
    reconciliation_started: Option<Instant>,
    observed_turn: bool,
}

impl State {
    // formal: blocked — Apply worker_update with a phase clock sample and emit the resulting metrics. | observation_boundary::waiting_status_tracks_the_first_turn
    fn update(
        &mut self,
        status: &'static str,
        phase: &'static str,
        waiting: &'static str,
        wake: Option<Instant>,
    ) {
        let update = worker_update(
            &WorkerPhase { status: self.status, phase: self.phase, waiting: self.waiting, wake: self.expected_wake },
            WorkerPhase { status, phase, waiting, wake },
            self.phase_started,
            Instant::now(),
        );
        if update.changed_status {
            tracing::info!(
                worker = self.name,
                status,
                "worker supervision state changed"
            );
        }
        self.status = update.next.status;
        self.phase = update.next.phase;
        self.phase_started = update.phase_started;
        self.waiting = update.next.waiting;
        self.expected_wake = update.next.wake;
        metrics::gauge!("cma_worker_execution_available", "worker" => self.name)
            .set(f64::from(update.available));
    }
}

#[derive(Serialize)]
pub struct Snapshot {
    pub worker: &'static str,
    pub required: bool,
    pub state: &'static str,
    phase: &'static str,
    phase_age_ms: u128,
    activity_age_ms: Option<u128>,
    expected_wake_in_ms: Option<u128>,
    waiting: &'static str,
    discovery_age_ms: Option<u128>,
    reconciliation_age_ms: Option<u128>,
}
impl Snapshot {
    // formal: core — Test availability from the snapshot's required flag and state. | health_decision::worker_is_available
    pub fn available(&self) -> bool {
        crate::worker_is_available(self.required, self.state)
    }
}
impl Activity {
    // formal: blocked — Allocate shared worker state and capture its initial clock. | observation_boundary::waiting_status_tracks_the_first_turn
    pub fn new(name: &'static str, required: bool) -> Self {
        Self(Arc::new(Mutex::new(State {
            name,
            required,
            status: "starting",
            phase: "starting",
            phase_started: Instant::now(),
            last_activity: None,
            expected_wake: None,
            waiting: "startup",
            discovery_started: None,
            reconciliation_started: None,
            observed_turn: false,
        })))
    }

    // formal: blocked — Compare shared allocation identity using Arc. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    pub fn shares_state_with(&self, other: &Activity) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    // formal: blocked — Acquire the activity lock and forward the update. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    fn update(
        &self,
        status: &'static str,
        phase: &'static str,
        waiting: &'static str,
        wake: Option<Instant>,
    ) {
        self.0.lock().unwrap().update(status, phase, waiting, wake);
    }
    // formal: blocked — Feed one clock sample to worker_restart and apply the startup state under the activity lock. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    fn begin_attempt(&self) {
        let mut state = self.0.lock().unwrap();
        let restart = worker_restart(Instant::now());
        state.observed_turn = restart.observed_turn;
        state.last_activity = restart.last_activity;
        // A scheduler can suspend before registering its first bounded wait.
        state.update(restart.phase.status, restart.phase.phase, restart.phase.waiting, restart.phase.wake);
        state.phase_started = restart.phase_started;
    }
    /// Called only by the actual scheduler, before its next bounded select.
    // formal: blocked — Sample the scheduling clock and update the locked activity using the proved status. | observation_boundary::waiting_status_tracks_the_first_turn
    pub fn waiting(&self, interval: Duration, reason: &'static str) {
        let mut state = self.0.lock().unwrap();
        let now = Instant::now();
        let status = crate::observation_decision::waiting_worker_status(state.observed_turn);
        state.update(status, "scheduling", reason, Some(now + interval));
        state.last_activity = Some(now);
    }
    /// Evidence that the recovered loop has actually driven its select/work
    /// path once. Merely constructing a replacement future is not recovery.
    // formal: blocked — Record the completed scheduler turn under the activity lock. | observation_boundary::waiting_status_tracks_the_first_turn
    pub fn scheduled(&self) {
        self.0.lock().unwrap().observed_turn = true;
    }
    // formal: blocked — Record the reconciliation clock under the lock and return its guard. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    pub fn reconciliation(&self) -> Reconciliation {
        self.0.lock().unwrap().reconciliation_started = Some(Instant::now());
        Reconciliation(self.clone())
    }
    // formal: blocked — Feed the observed Tokio ages to worker_watch and apply its stall status and availability under the lock. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    fn check(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        let now = Instant::now();
        let wake_age = state
            .expected_wake
            .and_then(|wake| now.checked_duration_since(wake))
            .map(|age| age.as_nanos());
        let discovery_age = state
            .discovery_started
            .and_then(|start| now.checked_duration_since(start))
            .map(|age| age.as_nanos());
        let (next, restart, available) = worker_watch(state.status, wake_age, discovery_age);
        if let Some(status) = next {
            state.status = status;
            tracing::warn!(
                worker = state.name,
                "worker suspected stalled; execution children retain ownership"
            );
        }
        metrics::gauge!("cma_worker_execution_available", "worker" => state.name)
            .set(f64::from(available));
        restart
    }
    // formal: blocked — Check live freshness and project the locked state and clock ages. | observation_boundary::waiting_status_tracks_the_first_turn
    pub fn snapshot(&self) -> Snapshot {
        // Also evaluate freshness when reading so a stopped watchdog cannot
        // leave a formerly healthy worker ready indefinitely.
        self.check();
        let state = self.0.lock().unwrap();
        Snapshot {
            worker: state.name,
            required: state.required,
            state: state.status,
            phase: state.phase,
            phase_age_ms: state.phase_started.elapsed().as_millis(),
            activity_age_ms: state.last_activity.map(|at| at.elapsed().as_millis()),
            expected_wake_in_ms: state
                .expected_wake
                .map(|at| at.saturating_duration_since(Instant::now()).as_millis()),
            waiting: state.waiting,
            discovery_age_ms: state.discovery_started.map(|at| at.elapsed().as_millis()),
            reconciliation_age_ms: state
                .reconciliation_started
                .map(|at| at.elapsed().as_millis()),
        }
    }
}

pub struct Reconciliation(Activity);
impl Drop for Reconciliation {
    // formal: blocked — Clear the recorded reconciliation observation under the activity lock. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().reconciliation_started = None;
    }
}

/// A separate deadline is permitted only for read-only discovery. Expiration
/// drops the query, releases its slot through the normal child completion path,
/// and never cancels an execution task or resets durable ownership.
// formal: blocked — Record read-only discovery, await the watchdog timer and clear the observation on exit. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
pub async fn discover<T, E>(
    activity: Option<Activity>,
    read: impl std::future::Future<Output = Result<T, E>>,
    timeout_error: E,
) -> Result<T, E> {
    struct Discovery(Option<Activity>);
    impl Drop for Discovery {
        // formal: blocked — Clear the discovery observation under the activity lock on every exit. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
        fn drop(&mut self) {
            if let Some(activity) = &self.0 {
                activity.0.lock().unwrap().discovery_started = None;
            }
        }
    }
    if let Some(activity) = &activity {
        activity.0.lock().unwrap().discovery_started = Some(Instant::now());
    }
    let _guard = Discovery(activity);
    tokio::time::timeout(DISCOVERY_DEADLINE, read)
        .await
        .unwrap_or(Err(timeout_error))
}

// formal: blocked — Configure the Tokio interval start, period and missed-tick behavior. | observation_boundary::worker_catalog_and_idle_ticker_keep_their_defaults
pub fn idle_discovery_ticker() -> tokio::time::Interval {
    let period = std::time::Duration::from_secs(5);
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker
}

/// `run` must contain only cancellation-safe scheduling awaits. All effectful
/// operations must be owned children in `owned`; they are never dropped on a
/// loop restart. Current callers select on timers, notifications and JoinSets.
/// `drain` runs once on shutdown, including shutdown during failure backoff,
/// retaining the scheduler's existing child-completion and drain deadlines.
// formal: blocked — Apply supervisor_shutdown and worker_retry to watch and clock observations before driving the async schedule. | a_late_discovery_marks_unavailable_before_the_scheduling_deadline
pub fn spawn<S, F, D>(
    mut owned: S,
    activity: Activity,
    shutdown: watch::Receiver<bool>,
    mut run: F,
    drain: D,
) -> JoinHandle<()>
where
    S: Send + 'static,
    F: for<'a> FnMut(&'a mut S, Activity, watch::Receiver<bool>) -> BoxFuture<'a, ()>
        + Send
        + 'static,
    D: for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut failures = Vec::new();
        let mut backoff = 1;
        loop {
            if supervisor_shutdown(*shutdown.borrow(), shutdown.has_changed().is_err()) {
                break;
            }
            activity.begin_attempt();
            let mut watch = tokio::time::interval(WATCH_INTERVAL);
            watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // The unwind/cancellation boundary excludes owned state. Dropping
            // a suspended scheduling future cannot cancel its execution children.
            let reason = {
                let attempt = AssertUnwindSafe(async {
                    run(&mut owned, activity.clone(), shutdown.clone()).await
                })
                .catch_unwind();
                tokio::pin!(attempt);
                loop {
                    tokio::select! {
                        biased;
                        result = &mut attempt => break if result.is_err() { "panic" } else { "exit" },
                        _ = cma_auth::shutdown::signalled(shutdown.clone()) => break "shutdown",
                        _ = watch.tick() => {
                            if supervisor_shutdown(*shutdown.borrow(), shutdown.has_changed().is_err()) {
                                activity.update("draining", "shutdown", "shutdown", None);
                            } else if activity.check() {
                                break "stall";
                            }
                        },
                    }
                }
            };
            if supervisor_shutdown(*shutdown.borrow(), shutdown.has_changed().is_err()) {
                break;
            }
            let name = activity.snapshot().worker;
            metrics::counter!("cma_worker_supervision_exits_total", "worker" => name, "reason" => reason).increment(1);
            let now = Instant::now();
            let observed: Vec<_> = failures.iter()
                .map(|at| (*at, now.duration_since(*at).as_nanos()))
                .collect();
            let retry = worker_retry(&observed, now, backoff);
            failures = retry.failures;
            backoff = retry.backoff;
            let status = retry.status;
            let delay = Duration::from_secs(retry.delay_seconds);
            activity.update(status, "recovery", status, Some(now + delay));
            tokio::select! {
                biased;
                _ = cma_auth::shutdown::signalled(shutdown.clone()) => break,
                _ = tokio::time::sleep(delay) => {},
            }
            metrics::counter!("cma_worker_restarts_total", "worker" => name).increment(1);
            backoff = crate::next_backoff(backoff);
        }
        activity.update("draining", "shutdown", "shutdown", None);
        drain(&mut owned).await;
        activity.update("stopped", "shutdown", "shutdown", None);
        // owned is dropped here. Any JoinSet remains structurally owned even
        // if the outer shutdown coordinator aborts this supervisor.
    })
}

#[cfg(test)]
mod tests;
