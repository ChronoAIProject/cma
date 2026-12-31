use cma_runtime::desktop_lifecycle::{
    desktop_cleanup, desktop_end_observed, desktop_launch_owner, desktop_publish_generation,
    desktop_ready_deadline, desktop_restart_failure, desktop_restart_visibility,
    desktop_retry_ready, desktop_start_outcome, DesktopCleanup, DesktopLaunchOwner,
    DesktopRetryWake, DesktopStartOutcome,
};
use cma_runtime::desktop_process_state::{
    desktop_next_attempt, desktop_supervised_generation, desktop_supervised_status, SupervisedState,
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

    pub(super) async fn start_with<Fut>(
        &self,
        startup_limit: Duration,
        mut launch: impl FnMut(DesktopLaunch) -> Fut + Send + 'static,
    ) where
        Fut: Future<Output = crate::failure::Result<Option<DesktopProcess>>> + Send + 'static,
    {
        let mut owner = self.owner.lock().await;
        if !desktop_launch_owner(&*owner) || *self.shutdown.borrow() {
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
            if *driver.shutdown.borrow() {
                return;
            }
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

    pub(super) async fn shutdown(&self) {
        self.signal_shutdown();
        let mut owner = self.owner.lock().await;
        if let ProcessOwner::Running(task) = &mut *owner {
            if let Err(error) = task.await {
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
                    if let Err(error) = result {
                        self.state.send_replace(State::Failed);
                        tracing::error!(%error, attempt, "desktop cleanup could not be proved");
                        child.fence();
                        // Retain the unreaped leader in this failed state.
                        stopped(self.shutdown.clone()).await;
                        return;
                    }
                    match end {
                        End::Shutdown => return,
                        End::Exit => tracing::warn!(
                            attempt,
                            elapsed_ms = ready_since
                                .map(|start| failed_at.duration_since(start).as_millis()),
                            "desktop generation exited"
                        ),
                        End::StartupTimeout => {
                            tracing::warn!(attempt, "desktop generation failed readiness")
                        }
                        End::Uncertain(_) => unreachable!("uncertain cleanup already fenced"),
                    }
                    delay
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

    fn record_failure(&mut self, at: Instant, ready_since: Option<Instant>) -> Option<Duration> {
        let retry = self.budget.failure(at, ready_since);
        if retry.is_none() {
            self.state.send_replace(State::Failed);
            tracing::error!("desktop exhausted its rolling restart budget");
        }
        retry
    }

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
                if Instant::now() >= deadline {
                    return Err(End::StartupTimeout);
                }
                if let Ok(listener) = authenticate(
                    &token,
                    &directory,
                    leader,
                    &token_map,
                    &mut backend,
                    &mut readiness_stage,
                )
                .await
                {
                    let remaining = deadline
                        .checked_duration_since(Instant::now())
                        .map(|time| time.as_nanos());
                    return desktop_ready_deadline(listener, remaining).ok_or(End::StartupTimeout);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let listener = tokio::select! {
            biased;
            () = stopped(self.shutdown.clone()) => Err(End::Shutdown),
            result = child.stopped() => Err(observed(result)),
            () = tokio::time::sleep_until(deadline) => Err(End::StartupTimeout),
            listener = readiness => listener,
        };
        // Retain the mapped descriptor even if readiness was cancelled.
        child.backend = backend;
        let listener = match listener {
            Ok(listener) => listener,
            Err(end) => {
                if matches!(end, End::Exit | End::StartupTimeout) {
                    tracing::warn!(
                        attempt,
                        failure_stage = readiness_stage,
                        failure_reason = if matches!(end, End::Exit) {
                            "launcher_exit"
                        } else {
                            "deadline"
                        },
                        elapsed_ms = start.elapsed().as_millis(),
                        "desktop generation startup failed"
                    );
                }
                return (end, None);
            }
        };
        if attempt == 0 {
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
            self.state.send_replace(State::Ready(generation));
            if let Some(confirmed) = first_ready {
                let _ = confirmed.send(());
            }
        }
        let result = tokio::select! {
            biased;
            () = stopped(self.shutdown.clone()) => End::Shutdown,
            result = child.stopped() => observed(result),
        };
        drop(owner);
        (result, Some(ready_since))
    }
}

// formal: core — Apply the checked guardian exit observation. | desktop_lifecycle::desktop_end_observed
fn observed(result: Result<(), String>) -> End {
    desktop_end_observed(result)
}

async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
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
