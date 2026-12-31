use cma_runtime::desktop_legacy_plan::desktop_join_error;
use cma_runtime::desktop_lifecycle::{
    desktop_cleanup, desktop_publish_generation, desktop_ready_deadline, desktop_restart_failure,
    desktop_restart_visibility, desktop_retry_ready, desktop_start_outcome, DesktopCleanup,
    DesktopLaunchOwner, DesktopRetryWake, DesktopStartOutcome,
};
use cma_runtime::desktop_process_state::{
    desktop_next_attempt, desktop_supervised_generation, desktop_supervised_status, SupervisedState,
};
use cma_runtime::desktop_supervision_plan::{
    supervised_active_wake, supervised_cleanup_result, supervised_fence_effects,
    supervised_first_generation, supervised_initial_gate, supervised_probe,
    supervised_probe_deadline, supervised_publication, supervised_retention,
    supervised_retry_budget, supervised_retry_wait, supervised_shutdown, supervised_start,
    supervised_startup_refusal, supervised_startup_wake, SupervisedActiveWake, SupervisedCleanup,
    SupervisedFenceEffect, SupervisedProbe, SupervisedPublication, SupervisedRetry,
    SupervisedShutdownStep, SupervisedStart, SupervisedStartupWake,
};
use std::{future::Future, time::Duration};

use cma_runtime::desktop_process_identity::desktop_process_stamp;
use tokio::sync::{oneshot, watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::restart_budget::RestartBudget;
use super::transport::authenticate;
use super::{DesktopGeneration, DesktopLaunch, DesktopProcess, DesktopState, DesktopUnavailable};
use crate::config::RuntimeConfig;

type State = SupervisedState<DesktopGeneration>;

type ProcessOwner = DesktopLaunchOwner<JoinHandle<()>>;

pub(crate) struct Supervision {
    config: RuntimeConfig,
    state: watch::Sender<State>,
    shutdown: watch::Sender<bool>,
    launch: DesktopLaunch,
    identity: watch::Sender<Option<(i32, u64)>>,
    owner: Mutex<ProcessOwner>,
}

impl Supervision {
    pub(super) fn new(config: RuntimeConfig) -> Self {
        Self {
            config,
            state: watch::Sender::new(State::Starting),
            shutdown: watch::Sender::new(false),
            launch: DesktopLaunch::default(),
            identity: watch::Sender::new(None),
            owner: Mutex::new(ProcessOwner::Starting),
        }
    }

    // formal: core — Apply the checked supervision status to the watched generation. | desktop_process_state::desktop_supervised_status
    pub(super) fn status(&self) -> DesktopState {
        let state = self.state.borrow();
        let invalidation = match &*state {
            State::Ready(generation) => generation.invalidation_status(),
            _ => None,
        };
        desktop_supervised_status(&state, invalidation)
    }

    // formal: core — Apply the checked generation and retry disposition. | desktop_process_state::desktop_supervised_generation
    pub(super) fn generation(&self) -> Result<DesktopGeneration, DesktopUnavailable> {
        let state = self.state.borrow();
        let invalidation = match &*state {
            State::Ready(generation) => generation.invalidation_status(),
            _ => None,
        };
        desktop_supervised_generation(&state, invalidation).cloned()
    }

    // formal: core — Read the watched identity and apply the checked procfs start time. | desktop_process_identity::desktop_process_stamp
    pub(super) fn live_process_identity(&self) -> Option<(i32, u64)> {
        (*self.identity.borrow()).and_then(|held| {
            desktop_process_stamp(held, super::guardian::leader_start_ticks(held.0))
        })
    }

    pub(crate) async fn start_background(&self, startup_limit: Duration) {
        let config = self.config.clone();
        self.start_with(startup_limit, move |gate| gate.start(config.clone()))
            .await;
    }

    // formal: core — Observe the owner and shutdown before granting the first launch. | desktop_supervision_plan::supervised_start
    pub(super) async fn start_with<Fut>(
        &self,
        startup_limit: Duration,
        mut launch: impl FnMut(DesktopLaunch) -> Fut + Send + 'static,
    ) where
        Fut: Future<Output = crate::failure::Result<Option<DesktopProcess>>> + Send + 'static,
    {
        let mut owner = self.owner.lock().await;
        if !matches!(
            supervised_start(&*owner, None),
            SupervisedStart::ObserveShutdown
        ) {
            return;
        }
        if !matches!(
            supervised_start(&*owner, Some(*self.shutdown.borrow())),
            SupervisedStart::Start
        ) {
            return;
        }
        let mut driver = Recovery {
            state: self.state.clone(),
            shutdown: self.shutdown.subscribe(),
            identity: self.identity.clone(),
            budget: RestartBudget::new(),
            startup_limit,
        };
        let gate = self.launch.clone();
        *owner = ProcessOwner::Running(tokio::spawn(async move {
            let Some(gate) = supervised_initial_gate(*driver.shutdown.borrow(), gate) else {
                return;
            };
            let mut launch = move || launch(gate.clone());
            match desktop_start_outcome(launch().await) {
                DesktopStartOutcome::Started(initial) => driver.run(initial, launch, None).await,
                DesktopStartOutcome::Stopped => {}
                DesktopStartOutcome::Failed(error) => {
                    tracing::error!(?error, "initial desktop could not launch");
                    driver.state.send_replace(State::Failed);
                }
            }
        }));
    }

    #[cfg(test)]
    pub(super) async fn wait_initial_ready(&self) -> bool {
        let mut state = self.state.subscribe();
        let shutdown = self.shutdown.subscribe();
        tokio::select! {
            biased;
            () = stopped(shutdown) => false,
            result = state.wait_for(|state| !matches!(state, State::Starting)) => {
                result.is_ok_and(|state| matches!(*state, State::Ready(_)))
            }
        }
    }

    // formal: core — Join the retained running task before clearing the owner. | desktop_supervision_plan::supervised_shutdown
    pub(super) async fn shutdown(&self) {
        self.signal_shutdown();
        let mut owner = self.owner.lock().await;
        if matches!(supervised_shutdown(&*owner), SupervisedShutdownStep::Join) {
            let ProcessOwner::Running(task) = &mut *owner else {
                unreachable!("a join requires the retained running owner");
            };
            if let Some(error) = desktop_join_error(task.await) {
                tracing::error!(%error, "desktop supervisor task failed");
            }
        }
        *owner = ProcessOwner::Stopped;
    }

    fn signal_shutdown(&self) {
        self.launch.close();
        self.shutdown.send_replace(true);
    }
}

impl Drop for Supervision {
    fn drop(&mut self) {
        self.signal_shutdown();
    }
}

struct Recovery {
    state: watch::Sender<State>,
    shutdown: watch::Receiver<bool>,
    identity: watch::Sender<Option<(i32, u64)>>,
    budget: RestartBudget,
    startup_limit: Duration,
}

type End = cma_runtime::desktop_lifecycle::DesktopEnd<String>;

impl Recovery {
    // formal: core — Apply the checked cleanup outcome and preserve the retained process until a fenced generation stops. | desktop_supervision_plan::supervised_cleanup_result
    async fn run<Fut>(
        &mut self,
        initial: DesktopProcess,
        mut launch: impl FnMut() -> Fut,
        mut first_ready: Option<oneshot::Sender<()>>,
    ) where
        Fut: Future<Output = crate::failure::Result<Option<DesktopProcess>>>,
    {
        let mut next = Ok(Some(initial));
        let mut attempt = 0_u64;
        loop {
            let retry = match desktop_start_outcome(next) {
                DesktopStartOutcome::Started(mut child) => {
                    self.identity.send_replace(child.live_process_identity());
                    let (end, ready_since) =
                        self.drive(&mut child, attempt, first_ready.take()).await;
                    let failed_at = Instant::now();
                    let delay = if desktop_restart_failure(&end) {
                        self.record_failure(failed_at, ready_since)
                    } else {
                        None
                    };
                    if desktop_restart_visibility(&end, &delay) {
                        self.state.send_replace(State::Restarting);
                    }
                    self.identity.send_replace(None);
                    let result = match desktop_cleanup(&end) {
                        DesktopCleanup::Fence(error) => Err(error.clone()),
                        DesktopCleanup::ConfirmReaped { wait_for_stop } => {
                            child.finish(!wait_for_stop).await
                        }
                    };
                    match supervised_cleanup_result(end, result, delay) {
                        SupervisedCleanup::Fence(error) => {
                            for effect in supervised_fence_effects(error) {
                                match effect {
                                    SupervisedFenceEffect::MarkFailed => {
                                        self.state.send_replace(State::Failed);
                                    }
                                    SupervisedFenceEffect::Report(error) => {
                                        tracing::error!(%error, attempt, "desktop cleanup could not be proved");
                                    }
                                    SupervisedFenceEffect::Fence => child.fence(),
                                    SupervisedFenceEffect::AwaitShutdown => {
                                        // Retain the unreaped leader in this failed state.
                                        stopped(self.shutdown.clone()).await;
                                    }
                                }
                            }
                            return;
                        }
                        SupervisedCleanup::Done => return,
                        SupervisedCleanup::Exited(retry) => {
                            tracing::warn!(
                                attempt,
                                elapsed_ms = ready_since
                                    .map(|start| failed_at.duration_since(start).as_millis()),
                                "desktop generation exited"
                            );
                            retry
                        }
                        SupervisedCleanup::TimedOut(retry) => {
                            tracing::warn!(attempt, "desktop generation failed readiness");
                            retry
                        }
                        SupervisedCleanup::Unconfirmed => {
                            unreachable!("uncertain cleanup already fenced")
                        }
                    }
                }
                DesktopStartOutcome::Stopped => return,
                DesktopStartOutcome::Failed(error) => {
                    tracing::warn!(%error, attempt, "replacement desktop did not start");
                    self.record_failure(Instant::now(), None)
                }
            };

            let Some(delay) = retry else { return };
            if !wait_to_retry(self.shutdown.clone(), delay).await {
                return;
            }
            next = launch().await;
            attempt = desktop_next_attempt(attempt);
        }
    }

    // formal: core — Preserve the selected retry or mark the supervisor failed after budget exhaustion. | desktop_supervision_plan::supervised_retry_budget
    fn record_failure(&mut self, at: Instant, ready_since: Option<Instant>) -> Option<Duration> {
        match supervised_retry_budget(self.budget.failure(at, ready_since)) {
            SupervisedRetry::Delay(delay) => Some(delay),
            SupervisedRetry::Exhausted => {
                self.state.send_replace(State::Failed);
                tracing::error!("desktop exhausted its rolling restart budget");
                None
            }
        }
    }

    // formal: core — Apply the ordered readiness observations and retain the backend before settling the wake. | desktop_supervision_plan::supervised_retention
    async fn drive(
        &mut self,
        child: &mut DesktopProcess,
        attempt: u64,
        first_ready: Option<oneshot::Sender<()>>,
    ) -> (End, Option<Instant>) {
        let start = Instant::now();
        let token = child.websocket_token().to_owned();
        let (files, leader) = child.display_directory();
        let directory = files.path.clone();
        let token_map = files.token_map.clone();
        let mut backend = None;
        let mut readiness_stage = "rfb_listener_identity";
        let deadline = start + self.startup_limit;
        let readiness = async {
            loop {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .map(|time| time.as_nanos());
                if !supervised_probe_deadline(remaining) {
                    return Err(End::StartupTimeout);
                }
                let observed = authenticate(
                    &token,
                    &directory,
                    leader,
                    &token_map,
                    &mut backend,
                    &mut readiness_stage,
                )
                .await;
                match supervised_probe(observed) {
                    SupervisedProbe::ConfirmDeadline(listener) => {
                        let remaining = deadline
                            .checked_duration_since(Instant::now())
                            .map(|time| time.as_nanos());
                        return desktop_ready_deadline(listener, remaining)
                            .ok_or(End::StartupTimeout);
                    }
                    SupervisedProbe::Wait(delay) => {
                        tokio::time::sleep(Duration::from_millis(delay)).await
                    }
                }
            }
        };
        let wake = tokio::select! {
            biased;
            () = stopped(self.shutdown.clone()) => SupervisedStartupWake::Shutdown,
            result = child.stopped() => SupervisedStartupWake::Launcher(result),
            () = tokio::time::sleep_until(deadline) => SupervisedStartupWake::Deadline,
            listener = readiness => SupervisedStartupWake::Ready(listener),
        };
        let observed = supervised_retention(supervised_startup_wake(wake), backend);
        // Retain the mapped descriptor even if readiness was cancelled.
        child.backend = observed.retained;
        let listener = match observed.result {
            Ok(listener) => listener,
            Err(end) => {
                if let Some(reason) = supervised_startup_refusal(&end) {
                    tracing::warn!(
                        attempt,
                        failure_stage = readiness_stage,
                        failure_reason = reason,
                        elapsed_ms = start.elapsed().as_millis(),
                        "desktop generation startup failed"
                    );
                }
                return (end, None);
            }
        };
        if supervised_first_generation(attempt) {
            tracing::info!(
                elapsed_ms = start.elapsed().as_millis(),
                "initial desktop ready"
            );
        } else {
            tracing::info!(
                attempt,
                elapsed_ms = start.elapsed().as_millis(),
                "replacement desktop ready"
            );
        }
        let ready_since = Instant::now();
        let (generation, owner) = DesktopGeneration::supervised(token, listener);
        {
            let shutdown = self.shutdown.borrow();
            if !desktop_publish_generation(*shutdown) {
                return (End::Shutdown, None);
            }
            for effect in supervised_publication(generation, first_ready) {
                match effect {
                    SupervisedPublication::Show(generation) => {
                        self.state.send_replace(State::Ready(generation));
                    }
                    SupervisedPublication::Confirm(confirmed) => {
                        let _ = confirmed.send(());
                    }
                    SupervisedPublication::Complete => {}
                }
            }
        }
        let wake = tokio::select! {
            biased;
            () = stopped(self.shutdown.clone()) => SupervisedActiveWake::Shutdown,
            result = child.stopped() => SupervisedActiveWake::Launcher(result),
        };
        let result = supervised_active_wake(wake);
        drop(owner);
        (result, Some(ready_since))
    }
}

// formal: core — Wait until the observed shutdown flag ends the current recovery. | desktop_supervision_plan::supervised_retry_wait
async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown
        .wait_for(|stopped| !supervised_retry_wait(*stopped))
        .await;
}

// formal: core — Preserve shutdown priority and apply the selected native wake reason. | desktop_lifecycle::desktop_retry_ready
async fn wait_to_retry(shutdown: watch::Receiver<bool>, delay: Duration) -> bool {
    let wake = tokio::select! {
        biased;
        () = stopped(shutdown) => DesktopRetryWake::Stopped,
        () = tokio::time::sleep(delay) => DesktopRetryWake::Elapsed,
    };
    desktop_retry_ready(wake)
}

#[cfg(test)]
mod tests;
