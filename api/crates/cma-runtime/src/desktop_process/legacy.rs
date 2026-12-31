use cma_runtime::desktop_lifecycle::{
    desktop_publish_generation, desktop_start_outcome, DesktopStartOutcome,
};
use cma_runtime::desktop_process_identity::desktop_generation_active;
use cma_runtime::desktop_process_state::{
    desktop_child_exited, desktop_legacy_generation, desktop_legacy_launch, desktop_legacy_status,
    desktop_observe_legacy_child, DesktopLaunchMonitor, LegacyState as State,
};
use std::future::Future;
use std::sync::{Arc, Mutex as SyncMutex};
use std::time::Duration;

use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{DesktopGeneration, DesktopLaunch, DesktopProcess, DesktopState, DesktopUnavailable};

pub(crate) const DESKTOP_PROBE_INTERVAL: Duration = Duration::from_millis(100);
const DESKTOP_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(50);

type LegacyState = State<DesktopGeneration>;

enum StartupOutcome {
    Ready,
    Exited,
    Timeout,
    Shutdown,
}

pub(crate) struct LegacyDesktop {
    config: Option<crate::config::RuntimeConfig>,
    fixture_token: Option<String>,
    state: watch::Sender<LegacyState>,
    shutdown: watch::Sender<bool>,
    launch: DesktopLaunch,
    process: Arc<SyncMutex<Option<DesktopProcess>>>,
    startup: Mutex<Option<JoinHandle<()>>>,
}

impl LegacyDesktop {
    pub(super) fn starting(config: crate::config::RuntimeConfig) -> Self {
        Self::pending(Some(config), None)
    }

    #[cfg(test)]
    pub(crate) fn new(process: DesktopProcess) -> Self {
        Self::pending(None, Some(process))
    }

    fn pending(
        config: Option<crate::config::RuntimeConfig>,
        process: Option<DesktopProcess>,
    ) -> Self {
        Self {
            config,
            fixture_token: None,
            state: watch::Sender::new(LegacyState::Starting),
            shutdown: watch::Sender::new(false),
            launch: DesktopLaunch::default(),
            process: Arc::new(SyncMutex::new(process)),
            startup: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn probe_only(token: String) -> Self {
        let mut desktop = Self::pending(None, None);
        desktop.fixture_token = Some(token);
        desktop
    }

    #[cfg(test)]
    pub(crate) fn ready_for_test(token: String) -> Self {
        let desktop = Self::probe_only(token.clone());
        desktop
            .state
            .send_replace(LegacyState::Ready(DesktopGeneration::legacy(token)));
        desktop
    }

    // formal: core — Observe the watched generation and project its checked status. | desktop_process_state::desktop_legacy_status
    pub(super) fn status(&self) -> DesktopState {
        let state = self.state.borrow();
        let (invalidation, exited) = self.observed_generation(&state);
        desktop_legacy_status(&state, invalidation, exited)
    }

    // formal: core — Observe the watched generation and apply the checked retry disposition. | desktop_process_state::desktop_legacy_generation
    pub(super) fn generation(&self) -> Result<DesktopGeneration, DesktopUnavailable> {
        let state = self.state.borrow();
        let (invalidation, exited) = self.observed_generation(&state);
        desktop_legacy_generation(&state, invalidation, exited).cloned()
    }

    // formal: core — Read the active generation observation before inspecting the child. | desktop_process_identity::desktop_generation_active
    fn observed_generation(
        &self,
        state: &LegacyState,
    ) -> (Option<std::result::Result<bool, ()>>, bool) {
        let LegacyState::Ready(generation) = state else {
            return (None, false);
        };
        let invalidation = generation.invalidation_status();
        let exited = desktop_generation_active(invalidation)
            && child_exited(
                &self.process,
                desktop_observe_legacy_child(&self.fixture_token),
            );
        (invalidation, exited)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn live_process_identity(&self) -> Option<(i32, u64)> {
        self.process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(DesktopProcess::live_process_identity)
    }

    pub(super) async fn start_background_with_probe<Fut>(
        &self,
        budget: Duration,
        connect: impl FnMut() -> Fut + Send + 'static,
    ) where
        Fut: Future<Output = bool> + Send + 'static,
    {
        let launch = self
            .config
            .clone()
            .map(|config| |gate: DesktopLaunch| gate.start(config));
        self.start_with(budget, connect, launch).await;
    }

    pub(super) async fn start_with<Fut, Start>(
        &self,
        budget: Duration,
        mut connect: impl FnMut() -> Fut + Send + 'static,
        launch: Option<impl FnOnce(DesktopLaunch) -> Start>,
    ) where
        Fut: Future<Output = bool> + Send + 'static,
        Start: Future<Output = crate::failure::Result<Option<DesktopProcess>>> + Send + 'static,
    {
        let mut startup = self.startup.lock().await;
        if !matches!(
            desktop_legacy_launch::<_, DesktopGeneration>(&*startup, None, None),
            DesktopLaunchMonitor::ReadShutdown
        ) {
            return;
        }
        let shutdown_requested = *self.shutdown.borrow();
        if !matches!(
            desktop_legacy_launch::<_, DesktopGeneration>(
                &*startup,
                Some(shutdown_requested),
                None
            ),
            DesktopLaunchMonitor::ReadState
        ) {
            return;
        }
        if !matches!(
            desktop_legacy_launch(
                &*startup,
                Some(shutdown_requested),
                Some(&*self.state.borrow()),
            ),
            DesktopLaunchMonitor::Start
        ) {
            return;
        }
        let state = self.state.clone();
        let shutdown = self.shutdown.subscribe();
        let process = Arc::clone(&self.process);
        let fixture_token = self.fixture_token.clone();
        let watch_child = desktop_observe_legacy_child(&fixture_token);
        let launch = launch.map(|start| start(self.launch.clone()));
        *startup = Some(tokio::spawn(async move {
            let started = Instant::now();
            if let Some(launch) = launch {
                match desktop_start_outcome(launch.await) {
                    DesktopStartOutcome::Started(child) => {
                        *process
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child);
                    }
                    DesktopStartOutcome::Stopped => return,
                    DesktopStartOutcome::Failed(error) => {
                        tracing::error!(?error, "initial desktop could not launch");
                        state.send_replace(LegacyState::Failed);
                        return;
                    }
                }
            }
            let probe_process = Arc::clone(&process);
            let probe = async move {
                loop {
                    if child_exited(&probe_process, watch_child) {
                        return StartupOutcome::Exited;
                    }
                    if connect().await {
                        return if child_exited(&probe_process, watch_child) {
                            StartupOutcome::Exited
                        } else {
                            StartupOutcome::Ready
                        };
                    }
                    tokio::time::sleep(DESKTOP_PROBE_INTERVAL).await;
                }
            };
            let outcome = tokio::select! {
                biased;
                () = stopped(shutdown.clone()) => StartupOutcome::Shutdown,
                () = wait_for_exit(&process, watch_child) => StartupOutcome::Exited,
                () = tokio::time::sleep(budget) => StartupOutcome::Timeout,
                outcome = probe => outcome,
            };
            match outcome {
                StartupOutcome::Ready => {
                    let token = process
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .as_ref()
                        .map(|child| child.websocket_token().to_owned())
                        .or(fixture_token)
                        .expect("a ready desktop owns a token");
                    let (generation, owner) = DesktopGeneration::legacy(token).with_invalidation();
                    {
                        let stopped_flag = shutdown.borrow();
                        if !desktop_publish_generation(*stopped_flag) {
                            drop_process(&process);
                            return;
                        }
                        state.send_replace(LegacyState::Ready(generation));
                    }
                    tracing::info!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop ready"
                    );
                    tokio::select! {
                        biased;
                        () = stopped(shutdown) => {}
                        () = wait_for_exit(&process, watch_child) => {
                            tracing::warn!("desktop launcher exited after readiness");
                        }
                    }
                    drop(owner);
                }
                StartupOutcome::Exited => {
                    tracing::error!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop exited before readiness"
                    );
                }
                StartupOutcome::Timeout => {
                    tracing::error!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop did not become ready"
                    );
                }
                StartupOutcome::Shutdown => {}
            }
            state.send_replace(LegacyState::Failed);
            drop_process(&process);
        }));
    }

    #[cfg(test)]
    pub(super) async fn wait_initial_ready(&self) -> bool {
        let mut state = self.state.subscribe();
        let mut shutdown = self.shutdown.subscribe();
        tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopped| *stopped) => false,
            result = state.wait_for(|state| !matches!(state, LegacyState::Starting)) => {
                result.is_ok_and(|state| matches!(*state, LegacyState::Ready(_)))
            }
        }
    }

    pub(super) async fn shutdown(&self) {
        self.signal_shutdown();
        let mut startup = self.startup.lock().await;
        if let Some(task) = startup.as_mut() {
            if let Err(error) = task.await {
                tracing::error!(%error, "desktop startup task failed");
            }
        }
        *startup = None;
        drop_process(&self.process);
    }

    fn signal_shutdown(&self) {
        self.launch.close();
        self.shutdown.send_replace(true);
    }
}

impl Drop for LegacyDesktop {
    fn drop(&mut self) {
        // The background task retains its process through shutdown even if
        // its owner is dropped while the blocking launch is in flight.
        self.signal_shutdown();
    }
}

async fn wait_for_exit(process: &SyncMutex<Option<DesktopProcess>>, watch_child: bool) {
    if !watch_child {
        std::future::pending::<()>().await;
    }
    while !child_exited(process, true) {
        tokio::time::sleep(DESKTOP_EXIT_POLL_INTERVAL).await;
    }
}

// formal: core — Read the retained native child only when watched and apply its absence or exit. | desktop_process_state::desktop_child_exited
fn child_exited(process: &SyncMutex<Option<DesktopProcess>>, watch_child: bool) -> bool {
    if !watch_child {
        return false;
    }
    let observed = process
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(DesktopProcess::has_exited_unreaped);
    desktop_child_exited(observed)
}

fn drop_process(process: &SyncMutex<Option<DesktopProcess>>) {
    let _ = process
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
}

async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}
