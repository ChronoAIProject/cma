use std::time::Duration;

use tokio::sync::{oneshot, watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::restart_budget::RestartBudget;
use super::transport::authenticate;
use super::{DesktopGeneration, DesktopProcess, DesktopState, DesktopUnavailable};
use crate::config::RuntimeConfig;

enum State {
    Starting,
    Ready(DesktopGeneration),
    Restarting,
    Failed,
}

enum ProcessOwner {
    Starting,
    Running(JoinHandle<()>),
    Stopped,
}

pub(crate) struct Supervision {
    config: RuntimeConfig,
    state: watch::Sender<State>,
    shutdown: watch::Sender<bool>,
    identity: watch::Sender<Option<(i32, u64)>>,
    owner: Mutex<ProcessOwner>,
}

impl Supervision {
    pub(super) fn new(config: RuntimeConfig) -> Self {
        Self {
            config,
            state: watch::Sender::new(State::Starting),
            shutdown: watch::Sender::new(false),
            identity: watch::Sender::new(None),
            owner: Mutex::new(ProcessOwner::Starting),
        }
    }

    pub(super) fn status(&self) -> DesktopState {
        match &*self.state.borrow() {
            State::Starting => DesktopState::Starting,
            State::Ready(generation) if generation.active() => DesktopState::Ready,
            State::Ready(_) | State::Restarting => DesktopState::Restarting,
            State::Failed => DesktopState::Failed,
        }
    }

    pub(super) fn generation(&self) -> Result<DesktopGeneration, DesktopUnavailable> {
        match &*self.state.borrow() {
            State::Ready(generation) if generation.active() => Ok(generation.clone()),
            State::Failed => Err(DesktopUnavailable { retryable: false }),
            _ => Err(DesktopUnavailable { retryable: true }),
        }
    }

    pub(super) fn live_process_identity(&self) -> Option<(i32, u64)> {
        (*self.identity.borrow())
            .filter(|&(pid, ticks)| super::guardian::leader_start_ticks(pid) == Some(ticks))
    }

    pub(crate) async fn start_background(&self, startup_limit: Duration) {
        let mut owner = self.owner.lock().await;
        if !matches!(*owner, ProcessOwner::Starting) || *self.shutdown.borrow() {
            return;
        }
        let config = self.config.clone();
        let mut driver = Recovery {
            state: self.state.clone(),
            shutdown: self.shutdown.subscribe(),
            identity: self.identity.clone(),
            budget: RestartBudget::new(),
            startup_limit,
        };
        *owner = ProcessOwner::Running(tokio::spawn(async move {
            if *driver.shutdown.borrow() {
                return;
            }
            match DesktopProcess::launch(config.clone()).await {
                Ok(initial) => {
                    driver
                        .run(initial, || DesktopProcess::start(&config), None)
                        .await;
                }
                Err(error) => {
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
        self.shutdown.send_replace(true);
        let mut owner = self.owner.lock().await;
        match std::mem::replace(&mut *owner, ProcessOwner::Stopped) {
            ProcessOwner::Running(task) => {
                if let Err(error) = task.await {
                    tracing::error!(%error, "desktop supervisor task failed");
                }
            }
            ProcessOwner::Starting | ProcessOwner::Stopped => {}
        }
    }
}

impl Drop for Supervision {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
    }
}

struct Recovery {
    state: watch::Sender<State>,
    shutdown: watch::Receiver<bool>,
    identity: watch::Sender<Option<(i32, u64)>>,
    budget: RestartBudget,
    startup_limit: Duration,
}

enum End {
    Exit,
    StartupTimeout,
    Shutdown,
    Uncertain(String),
}

impl Recovery {
    async fn run(
        &mut self,
        initial: DesktopProcess,
        mut launch: impl FnMut() -> crate::failure::Result<DesktopProcess>,
        mut first_ready: Option<oneshot::Sender<()>>,
    ) {
        let initial_started = Instant::now();
        let mut next = Ok(initial);
        let mut attempt = 0_u64;
        loop {
            let retry = match next {
                Ok(mut child) => {
                    self.identity.send_replace(child.live_process_identity());
                    let (end, ready_since) =
                        self.drive(&mut child, attempt, first_ready.take()).await;
                    let failed_at = Instant::now();
                    let delay = match &end {
                        End::Exit | End::StartupTimeout
                            if attempt == 0 && ready_since.is_none() =>
                        {
                            tracing::error!(
                                elapsed_ms = initial_started.elapsed().as_millis(),
                                "initial desktop did not become ready"
                            );
                            self.state.send_replace(State::Failed);
                            None
                        }
                        End::Exit | End::StartupTimeout => {
                            self.record_failure(failed_at, ready_since)
                        }
                        _ => None,
                    };
                    if delay.is_some() || matches!(end, End::Shutdown) {
                        self.state.send_replace(State::Restarting);
                    }
                    self.identity.send_replace(None);
                    let result = match &end {
                        End::Uncertain(error) => Err(error.clone()),
                        _ => child.finish(matches!(end, End::Exit)).await,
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
                Err(error) => {
                    tracing::warn!(%error, attempt, "replacement desktop did not start");
                    self.record_failure(Instant::now(), None)
                }
            };

            let Some(delay) = retry else { return };
            if !wait_to_retry(self.shutdown.clone(), delay).await {
                return;
            }
            // Holding the watch read guard orders the spawn against shutdown
            // publishing its stop signal, including at the end of backoff.
            next = {
                let shutdown = self.shutdown.borrow();
                if *shutdown {
                    return;
                }
                launch()
            };
            attempt = attempt.saturating_add(1);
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
                    return if Instant::now() < deadline {
                        Ok(listener)
                    } else {
                        Err(End::StartupTimeout)
                    };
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
            if *shutdown {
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

fn observed(result: Result<(), String>) -> End {
    match result {
        Ok(()) => End::Exit,
        Err(error) => End::Uncertain(error),
    }
}

async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}

async fn wait_to_retry(shutdown: watch::Receiver<bool>, delay: Duration) -> bool {
    tokio::select! {
        biased;
        () = stopped(shutdown) => false,
        () = tokio::time::sleep(delay) => true,
    }
}

#[cfg(test)]
mod tests;
