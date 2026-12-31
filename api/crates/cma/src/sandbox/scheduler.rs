use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::store::SandboxStoreError;
use tokio::sync::{watch, Notify};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

use super::worker::SandboxWorker;
use super::workspace_worker::WorkspaceWorker;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::store::agent_capacity_recovery::RecoveryCursor;
use cma_sandbox_ops::capacity_scheduler::CapacityRecoverySweep;

const DEFAULT_SWEEP_INTERVAL: Duration = Duration::from_secs(3);
const SUPERVISION_INTERVAL: Duration = Duration::from_secs(1);
const SANDBOX_CONCURRENT_SWEEPS: usize = 16;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PENDING_RETRY_WAKES: usize = 256;
const RETRY_CLOCK_SKEW_CAP: Duration = Duration::from_secs(5);
const RETRY_WAKE_JITTER_MARGIN: Duration = Duration::from_millis(10);

/// Coalesced process-local delayed wake hints for `SandboxScheduler`.
/// Durable `op_retry_at_ms` in MongoDB remains the sole authority; this wakes
/// the local scheduler right at `ready_at` instead of waiting for the 3s sweep.
#[derive(Default)]
pub(crate) struct RetryWake {
    deadlines: Mutex<BTreeSet<Instant>>,
    changed: Notify,
}

impl RetryWake {
    pub(crate) fn schedule(&self, ready_at: Instant) {
        let mut deadlines = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let previous = deadlines.first().copied();
        if deadlines.len() >= MAX_PENDING_RETRY_WAKES {
            if deadlines.last().is_some_and(|&latest| ready_at >= latest) {
                return;
            }
            deadlines.pop_last();
        }
        deadlines.insert(ready_at);
        let earlier = previous.is_none_or(|current| ready_at < current);
        drop(deadlines);
        if earlier {
            self.changed.notify_one();
        }
    }

    /// Arm a retry wake that respects both the caller's monotonic server-clock
    /// deadline (`wake_at`) and local wall-clock discovery (`op_retry_at_ms <= now_ms`),
    /// with a small cushion for sub-10ms Mongo RTT / clock jitter.
    pub(crate) fn schedule_with_wall_clock(&self, wake_at: Instant, ready_at_ms: i64) {
        let now_instant = Instant::now();
        let server_wait = wake_at.saturating_duration_since(now_instant);
        let local_wait = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .and_then(|local_now_ms| {
                u64::try_from(ready_at_ms.saturating_sub(local_now_ms).max(0)).ok()
            })
            .map(Duration::from_millis)
            .filter(|local| local.abs_diff(server_wait) <= RETRY_CLOCK_SKEW_CAP)
            .unwrap_or(Duration::ZERO);
        let wait = server_wait.max(local_wait);
        let target = if wait.is_zero() {
            now_instant
        } else {
            now_instant
                .checked_add(wait.saturating_add(RETRY_WAKE_JITTER_MARGIN))
                .unwrap_or(wake_at)
        };
        self.schedule(target);
    }

    fn earliest(&self) -> Option<Instant> {
        self.deadlines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .first()
            .copied()
    }

    fn take_due(&self, now: Instant) -> bool {
        let mut deadlines = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let mut due = false;
        while deadlines.first().is_some_and(|&deadline| deadline <= now) {
            deadlines.pop_first();
            due = true;
        }
        due
    }
}

/// Periodically offers due durable steps; the store grants per-resource authority.
pub(crate) struct SandboxScheduler {
    worker: Arc<dyn SandboxSweep>,
    sweep_interval: Duration,
    concurrent_sweeps: usize,
    admitted: Arc<Notify>,
    retry_wake: Arc<RetryWake>,
}

#[async_trait::async_trait]
trait SandboxSweep: Send + Sync {
    async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError>;
}

struct RoutedSweep<W> {
    worker: Arc<W>,
    routing: DispatchRouting,
}

#[async_trait::async_trait]
impl SandboxSweep for CapacityRecoverySweep<RecoveryCursor> {
    async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        CapacityRecoverySweep::run_due(self, now)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable(
                    "accepted capacity recovery discovery unavailable".into(),
                )
            })
    }
}

#[async_trait::async_trait]
impl SandboxSweep for RoutedSweep<SandboxWorker> {
    async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let _priority = crate::background::shared().foreground();
        self.worker.run_due_in(now, &self.routing).await
    }
}

#[async_trait::async_trait]
impl SandboxSweep for RoutedSweep<WorkspaceWorker> {
    async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let _priority = crate::background::shared().foreground();
        self.worker.run_due_in(now, &self.routing).await
    }
}

/// One lifecycle sweep, exactly as the scheduler spawns it: the sweep future
/// is built and polled inside its own task on a runtime worker.
async fn sweep_task(worker: Arc<dyn SandboxSweep>) -> Result<usize, SandboxStoreError> {
    layer2_core::diagnostic_context::DiagnosticContext::background("sandbox_scheduler")
        .scope(worker.run_due(SystemTime::now()))
        .await
}

/// The routed Sandbox sweep task the production scheduler spawns.
#[cfg(test)]
pub(crate) fn routed_sandbox_sweep_task(
    worker: Arc<SandboxWorker>,
    routing: DispatchRouting,
) -> impl std::future::Future<Output = Result<usize, SandboxStoreError>> + Send + 'static {
    sweep_task(Arc::new(RoutedSweep { worker, routing }))
}

impl SandboxScheduler {
    pub(crate) fn for_capacity_recovery(
        worker: Arc<CapacityRecoverySweep<RecoveryCursor>>,
    ) -> Self {
        Self {
            worker,
            sweep_interval: Duration::from_secs(5),
            concurrent_sweeps: 1,
            admitted: Arc::new(Notify::new()),
            retry_wake: Arc::default(),
        }
    }

    pub(crate) fn new(worker: Arc<SandboxWorker>, routing: DispatchRouting) -> Self {
        Self {
            worker: Arc::new(RoutedSweep { worker, routing }),
            sweep_interval: DEFAULT_SWEEP_INTERVAL,
            concurrent_sweeps: SANDBOX_CONCURRENT_SWEEPS,
            admitted: Arc::new(Notify::new()),
            retry_wake: Arc::default(),
        }
    }

    pub(crate) fn for_workspaces(worker: Arc<WorkspaceWorker>, routing: DispatchRouting) -> Self {
        Self {
            worker: Arc::new(RoutedSweep { worker, routing }),
            sweep_interval: DEFAULT_SWEEP_INTERVAL,
            concurrent_sweeps: 1,
            admitted: Arc::new(Notify::new()),
            retry_wake: Arc::default(),
        }
    }

    pub(crate) fn with_admission_wake(mut self, admitted: Arc<Notify>) -> Self {
        self.admitted = admitted;
        self
    }

    pub(crate) fn with_retry_wake(mut self, retry_wake: Arc<RetryWake>) -> Self {
        self.retry_wake = retry_wake;
        self
    }

    #[cfg(test)]
    fn with_interval<W>(worker: Arc<W>, sweep_interval: Duration) -> Self
    where
        W: SandboxSweep + 'static,
    {
        assert!(!sweep_interval.is_zero());
        Self {
            worker,
            sweep_interval,
            concurrent_sweeps: 1,
            admitted: Arc::new(Notify::new()),
            retry_wake: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.spawn_supervised(
            shutdown,
            crate::worker_supervision::Workers::new().get("sandboxes"),
        )
    }

    pub(crate) fn spawn_supervised(
        self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let owned = (self, JoinSet::new());
        crate::worker_supervision::spawn(
            owned,
            activity,
            shutdown,
            |(scheduler, sweeps), activity, mut shutdown| {
                Box::pin(async move {
                    let name = activity.snapshot().worker;
                    let telemetry = crate::telemetry::worker::Worker::start(name);
                    let poll_interval = scheduler.sweep_interval.min(SUPERVISION_INTERVAL);
                    let mut activity_tick = tokio::time::interval(poll_interval);
                    activity_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    let mut ticker = tokio::time::interval(scheduler.sweep_interval);
                    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    loop {
                        activity.waiting(
                            poll_interval,
                            if sweeps.len() >= scheduler.concurrent_sweeps {
                                "execution_slots"
                            } else {
                                "idle_scan"
                            },
                        );
                        telemetry.heartbeat();
                        telemetry.queue(0, sweeps.len());
                        if *shutdown.borrow() {
                            break;
                        }
                        let mut retry_changed =
                            std::pin::pin!(scheduler.retry_wake.changed.notified());
                        retry_changed.as_mut().enable();
                        let next_retry = scheduler.retry_wake.earliest();
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    break;
                                }
                            }
                            result = sweeps.join_next(), if !sweeps.is_empty() => {
                                let outcome = match &result {
                                    Some(Ok(Ok(_))) => "ok",
                                    Some(Ok(Err(_))) => "error",
                                    _ => "terminated",
                                };
                                crate::telemetry::worker::completed(name, "execution", outcome);
                                match result {
                                    Some(Ok(Ok(completed))) if completed > 0 => {
                                        tracing::debug!(completed, "sandbox lifecycle work completed");
                                    }
                                    Some(Ok(Ok(_))) | None => {}
                                    Some(Ok(Err(error))) => {
                                        tracing::error!(error = %error, "sandbox lifecycle sweep failed");
                                    }
                                    Some(Err(error)) => {
                                        tracing::error!(error = %error, "sandbox lifecycle sweep terminated unexpectedly");
                                    }
                                }
                            }
                            _ = activity_tick.tick() => {}
                            _ = ticker.tick() => {
                                if sweeps.len() < scheduler.concurrent_sweeps {
                                    scheduler.retry_wake.take_due(Instant::now());
                                    let worker = Arc::clone(&scheduler.worker);
                                    // A slow transfer must not prevent another resource (or a
                                    // newly fenced cancellation) from claiming its due work.
                                    sweeps.spawn(sweep_task(worker));
                                }
                            }
                            // Do not consume the retained hint while capacity is full.
                            _ = scheduler.admitted.notified(), if sweeps.len() < scheduler.concurrent_sweeps => {
                                scheduler.retry_wake.take_due(Instant::now());
                                let worker = Arc::clone(&scheduler.worker);
                                sweeps.spawn(sweep_task(worker));
                            }
                            _ = &mut retry_changed => {}
                            _ = deadline_wake(next_retry),
                                if next_retry.is_some() && sweeps.len() < scheduler.concurrent_sweeps =>
                            {
                                let due_at = next_retry
                                    .expect("retry wake branch is enabled only with a deadline")
                                    .max(Instant::now());
                                if scheduler.retry_wake.take_due(due_at) {
                                    let worker = Arc::clone(&scheduler.worker);
                                    sweeps.spawn(sweep_task(worker));
                                }
                            }
                        }
                        activity.scheduled();
                    }
                })
            },
            |(_, sweeps)| {
                Box::pin(async move {
                    let drain = async {
                        while let Some(result) = sweeps.join_next().await {
                            if let Ok(Err(error)) = result {
                                tracing::error!(%error, "sandbox lifecycle sweep failed during drain");
                            }
                        }
                    };
                    if tokio::time::timeout(DRAIN_TIMEOUT, drain).await.is_err() {
                        tracing::warn!(pending = sweeps.len(), "sandbox scheduler drain timed out");
                        sweeps.shutdown().await;
                    }
                })
            },
        )
    }
}

async fn deadline_wake(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
