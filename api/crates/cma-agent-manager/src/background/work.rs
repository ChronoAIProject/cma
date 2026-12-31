use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use layer2_core::sandbox::store::SandboxStoreError;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit},
    time::Instant,
};

use super::BackgroundBudget;
use crate::background_decision::{
    attempt_finish_plan, attempt_reason, attempt_start_allowed, idle_wake_plan, jitter_millis,
};
use crate::background_work_decision::{
    background_due, jitter_sample_needed, pending_start, select_work_permit, timed_outcome,
    wake_deadline, work_cancellation, work_completion, work_millis, TimedOutcome, WorkAdmission,
};

struct Progress {
    active: bool,
    next: Instant,
    failures: u32,
    pending_since: Option<Instant>,
    completed: u64,
}

#[derive(Clone)]
pub struct BackgroundWork {
    budget: Arc<BackgroundBudget>,
    name: &'static str,
    deadline: Duration,
    interval: Duration,
    progress: Arc<Mutex<Progress>>,
    wake: Arc<Notify>,
}

impl BackgroundWork {
    // formal: blocked — Initialize scheduler timestamps and Tokio wake state. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn new(
        budget: Arc<BackgroundBudget>,
        name: &'static str,
        deadline: Duration,
        interval: Duration,
    ) -> Self {
        Self {
            budget,
            name,
            deadline,
            interval,
            progress: Arc::new(Mutex::new(Progress {
                active: false,
                next: Instant::now(),
                failures: 0,
                pending_since: None,
                completed: 0,
            })),
            wake: Arc::new(Notify::new()),
        }
    }

    /// A deferred attempt is not polled and never enters the driver's queue.
    /// Callers retain durable cursors/identities and retry the same work later.
    // formal: blocked — Pass one non-resumable operation into the async scheduler. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub async fn run<T, F>(
        &self,
        operation: impl FnOnce() -> F,
    ) -> Result<Option<T>, SandboxStoreError>
    where
        F: Future<Output = Result<T, SandboxStoreError>>,
    {
        self.run_with(operation, |_| true, None).await
    }

    /// `false` yields a resumable sweep without counting a completion or failure.
    // formal: blocked — Pass the operation completion value into the async scheduler. | background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    pub async fn run_resumable<F>(
        &self,
        operation: impl FnOnce() -> F,
    ) -> Result<Option<bool>, SandboxStoreError>
    where
        F: Future<Output = Result<bool, SandboxStoreError>>,
    {
        self.run_with(operation, |complete| *complete, None).await
    }

    // formal: blocked — Wait directly on the existing Tokio shared semaphore. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub async fn acquire_startup_permit(&self) -> OwnedSemaphorePermit {
        // Queue on the shared semaphore even if foreground work is active.
        // Startup still consumes one of the existing slots.
        self.budget.slots.clone().acquire_owned().await.unwrap()
    }

    // formal: blocked — Pass the previously granted permit into the async scheduler. | background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    pub async fn run_resumable_with_permit<F>(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        operation: impl FnOnce() -> F,
    ) -> Result<Option<bool>, SandboxStoreError>
    where
        F: Future<Output = Result<bool, SandboxStoreError>>,
    {
        self.run_with(operation, |complete| *complete, permit).await
    }

    // formal: core — Preserve the operation result and apply the proved timeout and completion outcomes. | background_work_decision::timed_outcome
    async fn run_with<T, F>(
        &self,
        operation: impl FnOnce() -> F,
        complete: impl FnOnce(&T) -> bool,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Result<Option<T>, SandboxStoreError>
    where
        F: Future<Output = Result<T, SandboxStoreError>>,
    {
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            let next = self.progress.lock().unwrap().next;
            if background_due(next.saturating_duration_since(Instant::now()).as_nanos()) {
                break;
            }
            tokio::select! {
                biased;
                _ = &mut woken => {},
                _ = tokio::time::sleep_until(next) => break,
            }
        }
        let Some(mut attempt) = self.try_start(permit) else {
            return Ok(None);
        };
        // Dropping the timeout releases the operation before its budget permit.
        // Callers must be replay-safe: a cancelled write is never proof of failure.
        let result = tokio::time::timeout(
            self.deadline,
            layer2_core::diagnostic_context::DiagnosticContext::background(self.name)
                .scope(operation()),
        )
        .await;
        let outcome = timed_outcome(result);
        let complete = match &outcome {
            TimedOutcome::Finished(Ok(value)) => Some(complete(value)),
            _ => None,
        };
        let reason = attempt_reason(matches!(outcome, TimedOutcome::TimedOut), complete);
        attempt.finish(reason);
        match outcome {
            TimedOutcome::Finished(result) => result.map(Some),
            TimedOutcome::TimedOut => Err(SandboxStoreError::Unavailable(format!(
                "{} background deadline exceeded",
                self.name
            ))),
        }
    }

    // formal: blocked — Acquire the background budget foreground guard. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn foreground(&self) -> super::Foreground {
        self.budget.foreground()
    }

    // formal: blocked — Read the next timestamp under the progress lock. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn next_run_at(&self) -> Instant {
        self.progress.lock().unwrap().next
    }

    /// Shorten an idle interval wait after a post-commit wake without bypassing
    /// failure backoff, budget deferral, or an active/yielded sweep.
    // formal: blocked — Sample remaining Tokio time for idle_wake_plan and apply wake_deadline under the progress lock. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn wake_idle(&self) -> bool {
        let now = Instant::now();
        let mut progress = self.progress.lock().unwrap();
        let Some(shorten) = idle_wake_plan(
            progress.active,
            progress.failures,
            progress.pending_since.is_some(),
            progress.next.saturating_duration_since(now).as_nanos(),
        ) else {
            return false;
        };
        progress.next = wake_deadline(shorten, progress.next, now);
        drop(progress);
        self.wake.notify_waiters();
        true
    }

    // formal: blocked — Request one dedicated Tokio permit before cloning the work. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn reserve_startup_attempt(&self) -> Option<Self> {
        Some(Self {
            budget: self.budget.reserve(1)?,
            ..self.clone()
        })
    }

    // formal: blocked — Clock and semaphore observations feed background_due, attempt_start_allowed, pending_start, select_work_permit and work_millis. | background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    fn try_start(&self, permit: Option<OwnedSemaphorePermit>) -> Option<Attempt> {
        let now = Instant::now();
        let mut progress = self.progress.lock().unwrap();
        if !attempt_start_allowed(
            progress.active,
            background_due(progress.next.saturating_duration_since(now).as_nanos()),
        ) {
            return None;
        }
        let pending_since = pending_start(progress.pending_since, now);
        progress.pending_since = Some(pending_since);
        // A timestamp lets the evaluator detect growing age while an attempt
        // is blocked; the sampled value does not need a running worker timer.
        let pending = cma_kit_telemetry::timestamp()
            - pending_since.elapsed().as_secs_f64();
        metrics::gauge!("cma_background_pending_since_timestamp_seconds", "work" => self.name)
            .set(pending);
        let permit = match select_work_permit(permit, || self.budget.try_enter()) {
            WorkAdmission::Acquired(permit) => permit,
            WorkAdmission::Defer(delay_ms) => {
                progress.next = now + jitter(delay_ms);
                metrics::counter!("cma_background_deferred_total", "work" => self.name).increment(1);
                tracing::info!(parent: None,
                    work = self.name, reason = "shared_budget_denied",
                    attempted = 0_u64, admitted = 0_u64, completed = 0_u64,
                    pending_ms = work_millis(pending_since.elapsed().as_millis()),
                    "background work deferred by shared budget"
                );
                return None;
            }
        };
        progress.active = true;
        metrics::gauge!("cma_background_active", "work" => self.name).set(1);
        Some(Attempt {
            work: self.clone(),
            started: now,
            finished: false,
            _permit: permit,
        })
    }
}

struct Attempt {
    work: BackgroundWork,
    started: Instant,
    finished: bool,
    _permit: OwnedSemaphorePermit,
}

impl Attempt {
    // formal: blocked — Apply attempt_finish_plan, work_completion and work_millis under the progress lock using Tokio clock samples. | background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    fn finish(&mut self, reason: &'static str) {
        let mut progress = self.work.progress.lock().unwrap();
        let pending_ms = progress
            .pending_since
            .map_or(0, |since| work_millis(since.elapsed().as_millis()));
        let (failures, completed, delay) = attempt_finish_plan(
            reason,
            progress.failures,
            work_millis(self.work.interval.as_millis()),
        );
        progress.failures = failures;
        let (pending, count) =
            work_completion(completed, progress.pending_since, progress.completed);
        progress.pending_since = pending;
        progress.completed = count.expect("background completion count overflow");
        progress.next = Instant::now() + jitter(delay);
        progress.active = false;
        metrics::gauge!("cma_background_active", "work" => self.work.name).set(0);
        metrics::counter!("cma_background_attempts_total", "work" => self.work.name, "outcome" => reason).increment(1);
        metrics::histogram!("cma_background_attempt_seconds", "work" => self.work.name, "outcome" => reason).record(self.started.elapsed().as_secs_f64());
        if completed {
            metrics::gauge!("cma_background_pending_since_timestamp_seconds", "work" => self.work.name).set(0);
            metrics::gauge!("cma_background_completion_timestamp_seconds", "work" => self.work.name).set(cma_kit_telemetry::timestamp());
        }
        self.finished = true;
        tracing::info!(
            work = self.work.name,
            reason,
            elapsed_ms = work_millis(self.started.elapsed().as_millis()),
            pending_ms,
            completed = progress.completed,
            retry_ms = work_millis(progress.next.saturating_duration_since(Instant::now()).as_millis()),
            "background work attempt completed"
        );
    }
}

impl Drop for Attempt {
    // formal: blocked — Apply work_cancellation before releasing the Tokio permit. | background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    fn drop(&mut self) {
        if let Some(reason) = work_cancellation(self.finished) {
            self.finish(reason);
        }
    }
}

// Equal jitter in [75%, 100%] keeps the bound explicit and avoids synchronized
// retry bursts across workers/processes. UUID randomness is already available.
// formal: core — Sample randomness only for positive delays and apply the proved millisecond jitter. | background_work_decision::jitter_sample_needed
fn jitter(millis: u64) -> Duration {
    if !jitter_sample_needed(millis) {
        return Duration::ZERO;
    }
    let random = uuid::Uuid::new_v4().as_u128() as u64;
    Duration::from_millis(jitter_millis(millis, random))
}
