use cma_runtime::desktop_legacy_plan::{
    desktop_join_error, desktop_shutdown_effects, legacy_end_report, legacy_exit_poll,
    legacy_initial, legacy_probe_step, legacy_ready_token, legacy_release_effects,
    legacy_startup_action, DesktopShutdownEffect, LegacyEnd, LegacyProbe, LegacyReleaseEffect,
    LegacyStartup, LegacyStartupAction, LEGACY_PROBE_MILLIS,
};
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

pub(crate) const DESKTOP_PROBE_INTERVAL: Duration = Duration::from_millis(LEGACY_PROBE_MILLIS);

type LegacyState = State<DesktopGeneration>;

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

    // formal: core — Preserve the initial configured arguments and shutdown state. | desktop_legacy_plan::legacy_initial
    fn pending(
        config: Option<crate::config::RuntimeConfig>,
        process: Option<DesktopProcess>,
    ) -> Self {
        let initial = legacy_initial(config, process);
        Self {
            config: initial.config,
            fixture_token: None,
            state: watch::Sender::new(LegacyState::Starting),
            shutdown: watch::Sender::new(initial.shutdown),
            launch: DesktopLaunch::default(),
            process: Arc::new(SyncMutex::new(initial.process)),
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

    // formal: core — Observe legacy admission, readiness and failure before applying the selected launch effects. | desktop_legacy_plan::legacy_startup_action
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
                    let exited = child_exited(&probe_process, watch_child);
                    if matches!(legacy_probe_step(exited, None, None), LegacyProbe::Exited) {
                        return LegacyStartup::Exited;
                    }
                    match legacy_probe_step(false, Some(connect().await), None) {
                        LegacyProbe::Confirm => {
                            let exited = child_exited(&probe_process, watch_child);
                            return match legacy_probe_step(false, Some(true), Some(exited)) {
                                LegacyProbe::Ready => LegacyStartup::Ready,
                                LegacyProbe::Exited => LegacyStartup::Exited,
                                _ => unreachable!("a completed probe settles readiness"),
                            };
                        }
                        LegacyProbe::Wait(delay) => {
                            tokio::time::sleep(Duration::from_millis(delay)).await
                        }
                        _ => unreachable!("a connection observation selects confirmation or delay"),
                    }
                }
            };
            let outcome = tokio::select! {
                biased;
                () = stopped(shutdown.clone()) => LegacyStartup::Shutdown,
                () = wait_for_exit(&process, watch_child) => LegacyStartup::Exited,
                () = tokio::time::sleep(budget) => LegacyStartup::Timeout,
                outcome = probe => outcome,
            };
            match legacy_startup_action(outcome) {
                LegacyStartupAction::Publish => {
                    let token = {
                        let retained = process
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let current = retained
                            .as_ref()
                            .map(|child| child.websocket_token().to_owned());
                        legacy_ready_token(current, fixture_token)
                            .expect("a ready desktop owns a token")
                    };
                    let (generation, owner) = DesktopGeneration::legacy(token).with_invalidation();
                    {
                        let stopped_flag = shutdown.borrow();
                        if !desktop_publish_generation(*stopped_flag) {
                            apply_release(&state, &process, false);
                            return;
                        }
                        state.send_replace(LegacyState::Ready(generation));
                    }
                    tracing::info!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop ready"
                    );
                    let end = tokio::select! {
                        biased;
                        () = stopped(shutdown) => LegacyEnd::Shutdown,
                        () = wait_for_exit(&process, watch_child) => LegacyEnd::Exited,
                    };
                    if legacy_end_report(end) {
                        tracing::warn!("desktop launcher exited after readiness");
                    }
                    drop(owner);
                }
                LegacyStartupAction::ReportExit => {
                    tracing::error!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop exited before readiness"
                    );
                }
                LegacyStartupAction::ReportTimeout => {
                    tracing::error!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "initial desktop did not become ready"
                    );
                }
                LegacyStartupAction::EndQuietly => {}
            }
            apply_release(&state, &process, true);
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

    // formal: core — Signal shutdown, wait for the retained task and report its exact join failure. | desktop_legacy_plan::desktop_join_error
    pub(super) async fn shutdown(&self) {
        self.signal_shutdown();
        let mut startup = self.startup.lock().await;
        if let Some(task) = startup.as_mut() {
            if let Some(error) = desktop_join_error(task.await) {
                tracing::error!(%error, "desktop startup task failed");
            }
        }
        *startup = None;
        drop_process(&self.process);
    }

    // formal: core — Close the launch gate before publishing the selected shutdown value. | desktop_legacy_plan::desktop_shutdown_effects
    fn signal_shutdown(&self) {
        for effect in desktop_shutdown_effects() {
            match effect {
                DesktopShutdownEffect::CloseLaunch => self.launch.close(),
                DesktopShutdownEffect::SetShutdown(value) => {
                    self.shutdown.send_replace(value);
                }
            }
        }
    }
}

impl Drop for LegacyDesktop {
    // formal: core — Signal the retained background owner through the shutdown effects. | desktop_legacy_plan::desktop_shutdown_effects
    fn drop(&mut self) {
        // The background task retains its process through shutdown even if
        // its owner is dropped while the blocking launch is in flight.
        self.signal_shutdown();
    }
}

// formal: core — Observe the child only for the selected polling schedule. | desktop_legacy_plan::legacy_exit_poll
async fn wait_for_exit(process: &SyncMutex<Option<DesktopProcess>>, watch_child: bool) {
    if let Some(poll) = legacy_exit_poll(watch_child) {
        while !child_exited(process, true) {
            tokio::time::sleep(Duration::from_millis(poll)).await;
        }
    } else {
        std::future::pending::<()>().await;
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

// formal: core — Apply the selected failure and child-release effects in order. | desktop_legacy_plan::legacy_release_effects
fn apply_release(
    state: &watch::Sender<LegacyState>,
    process: &SyncMutex<Option<DesktopProcess>>,
    record_failure: bool,
) {
    for effect in legacy_release_effects(record_failure) {
        match effect {
            LegacyReleaseEffect::Fail => {
                state.send_replace(LegacyState::Failed);
            }
            LegacyReleaseEffect::Release => drop_process(process),
            LegacyReleaseEffect::Finish => {}
        }
    }
}

// formal: no decision — Remove and drop the retained process under its mutex.
fn drop_process(process: &SyncMutex<Option<DesktopProcess>>) {
    let _ = process
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
}

async fn stopped(mut shutdown: watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}
