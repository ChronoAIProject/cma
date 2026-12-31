//! Bounded, payload-free observations of startup barriers.
use std::{future::Future, time::Instant};

use crate::config::features::ManagedMachineUpdates;
use crate::startup_timing_decision::{
    startup_phase_advances, startup_phase_drop, startup_phase_item_count, startup_phase_label,
    startup_scope_warns,
};

tokio::task_local! {
    static PROGRESS: tokio::sync::watch::Sender<tokio::time::Instant>;
}

pub struct Progress(tokio::sync::watch::Sender<tokio::time::Instant>);

impl Progress {
    #[allow(
        clippy::new_without_default,
        reason = "the constructor starts the progress clock"
    )]
    // formal: blocked — Create a Tokio watch channel at the current time. | startup_timing_boundary::progress_scope_extends_only_its_own_deadline
    pub fn new() -> Self {
        Self(tokio::sync::watch::channel(tokio::time::Instant::now()).0)
    }

    // formal: blocked — Bind the progress sender for the lifetime of the awaited work. | startup_timing_boundary::progress_scope_extends_only_its_own_deadline
    pub async fn scope<T>(&self, work: impl Future<Output = T>) -> T {
        PROGRESS.scope(self.0.clone(), work).await
    }

    // formal: blocked — Wait on the watch receiver and reset the deadline after newly observed progress. | startup_timing_boundary::progress_scope_extends_only_its_own_deadline
    pub async fn stalled(&self, limit: std::time::Duration) {
        let mut latest = self.0.subscribe();
        loop {
            let deadline = *latest.borrow_and_update() + limit;
            tokio::select! {
                biased;
                _ = latest.changed() => (),
                () = tokio::time::sleep_until(deadline) => return,
            }
        }
    }
}

// formal: blocked — Publish the current time through the task-local progress watch if installed. | startup_timing_boundary::progress_scope_extends_only_its_own_deadline
pub fn record_progress() {
    let _ = PROGRESS.try_with(|progress| {
        progress.send_replace(tokio::time::Instant::now());
    });
}

// formal: blocked — Observe the existence of the current task-local progress watch. | startup_timing_boundary::progress_scope_extends_only_its_own_deadline
pub fn tracking_progress() -> bool {
    PROGRESS.try_with(|_| ()).is_ok()
}

// formal: blocked — Emit a payload-free trace at the level selected by scope and image-origin configuration. | startup_timing_boundary::observations_keep_results_and_count_only_success
pub fn observe_managed_machine_scope(
    scope: ManagedMachineUpdates,
    runtime_image_origin_enabled: bool,
) {
    let mode = scope.mode();
    if startup_scope_warns(mode, runtime_image_origin_enabled) {
        tracing::warn!(
            target: "cma_startup",
            parent: None,
            setting = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES",
            mode,
            runtime_image_origin_enabled,
            "Disabled Machine scope blocks origin qualification and new managed Machine update admission"
        );
    } else {
        tracing::info!(
            target: "cma_startup",
            parent: None,
            setting = "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES",
            mode,
            runtime_image_origin_enabled,
            "Managed Machine runtime update scope"
        );
    }
}

pub struct Phase {
    name: &'static str,
    started: Instant,
    finished: bool,
}

impl Phase {
    // formal: blocked — Start the monotonic clock for the named tracing phase. | startup_timing_boundary::observations_keep_results_and_count_only_success
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            started: Instant::now(),
            finished: false,
        }
    }

    // formal: blocked — Record progress on an accepted outcome and emit the phase observation. | startup_timing_boundary::observations_keep_results_and_count_only_success
    pub fn finish(mut self, outcome: &'static str, count: Option<usize>) {
        self.finished = true;
        if startup_phase_advances(outcome) {
            record_progress();
        }
        self.emit(outcome, count);
    }

    // formal: core — Emit elapsed time and the proved count fields without the caller span. | startup_timing_decision::startup_phase_item_count
    fn emit(&self, outcome: &'static str, count: Option<usize>) {
        let (item_count, count_known) = startup_phase_item_count(count);
        tracing::info!(
            target: "cma_startup",
            parent: None,
            phase = self.name,
            elapsed_ms = self.started.elapsed().as_millis(),
            outcome,
            item_count,
            count_known,
            "API startup phase completed"
        );
    }
}

impl Drop for Phase {
    // formal: blocked — Emit cancellation only if this phase never reported a finish. | startup_timing_boundary::observations_keep_results_and_count_only_success
    fn drop(&mut self) {
        if let Some(label) = startup_phase_drop(self.finished) {
            self.emit(label, None);
        }
    }
}

// formal: blocked — Await the operation, project its tracing outcome, and return its original result. | startup_timing_boundary::observations_keep_results_and_count_only_success
pub async fn observe<T, E>(
    name: &'static str,
    future: impl Future<Output = Result<T, E>>,
    count: impl FnOnce(&T) -> Option<usize>,
) -> Result<T, E> {
    let phase = Phase::new(name);
    let result = future.await;
    phase.finish(
        startup_phase_label(result.is_ok()),
        result.as_ref().ok().and_then(count),
    );
    result
}

#[cfg(test)]
#[path = "startup_timing_tests.rs"]
mod tests;
