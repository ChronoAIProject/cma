//! Bounded wake-ups over durable admissions; queue contents are never authority.
use crate::ingress::routing_store::{AdmittedPlan, EventIdentity, PlanStore, RecoveryPage};
use crate::replicas::diagnostics::{LogLimit, ScanError, Stage};
use cmaeg_engine::WorkSelection;
pub use cmaeg_engine::{Disposition, ScheduleConfig, ScheduleReport};
use cmaeg_execution::turns::routed_scheduler::stopped;
use futures_util::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch, Notify};

/// Executors must use the persisted target and fenced journal before effects.
/// Returning Retry never authorizes another provider POST or platform send.
pub trait TargetExecutor: Send + Sync {
    fn execute<'a>(&'a self, work: &'a WorkItem) -> BoxFuture<'a, Disposition>;
}

pub trait RecoverySource: Send + Sync {
    fn start_measurement(&self) -> Option<crate::telemetry::provider_start::Measurement> {
        None
    }
    fn has_pending_repair(&self) -> bool {
        false
    }
    fn page<'a>(&'a self, after: Option<&'a str>)
        -> BoxFuture<'a, Result<RecoveryPage, ScanError>>;
}
impl RecoverySource for PlanStore {
    fn start_measurement(&self) -> Option<crate::telemetry::provider_start::Measurement> {
        self.start_measurement.clone()
    }
    fn page<'a>(
        &'a self,
        after: Option<&'a str>,
    ) -> BoxFuture<'a, Result<RecoveryPage, ScanError>> {
        Box::pin(async move {
            self.recover_all_page(after, 32)
                .await
                .map_err(|e| ScanError::new(e, Stage::AdmissionScan, None))
        })
    }
}

#[derive(Clone)]
pub struct WorkItem {
    pub identity: EventIdentity,
    pub target_id: String,
    /// Immutable admission confirmed before a local notification; recovery reloads it.
    pub(crate) admitted: Option<Arc<AdmittedPlan>>,
}
impl WorkSelection for WorkItem {
    fn key(&self) -> (String, String) {
        (self.identity.admission_id(), self.target_id.clone())
    }
    fn serial_key(&self) -> (String, String) {
        (self.identity.record_id.to_string(), self.target_id.clone())
    }
}

#[test]
fn application_drain_fits_the_routed_scheduler_bound() {
    let config = ScheduleConfig {
        drain_timeout: crate::TurnConfig::default().drain,
        ..ScheduleConfig::default()
    };
    assert_eq!(config.drain_timeout, Duration::from_secs(660));
    assert!(config.valid());
    assert!(!ScheduleConfig {
        drain_timeout: Duration::from_secs(661),
        ..config
    }
    .valid());
}

#[derive(Clone)]
pub struct ScheduleHandle {
    sender: mpsc::Sender<WorkItem>,
    wake: Arc<Notify>,
}
impl ScheduleHandle {
    /// Closed on shutdown or loss of recovery; fresh admissions must pause.
    pub fn accepting(&self) -> bool {
        !self.sender.is_closed()
    }
    /// Only call after admission commits. Full/closed queues do not lose work:
    /// the durable scan will find the original manifest after restart or pressure.
    /// False means this local wake-up did not enqueue every target.
    pub fn notify(&self, plan: &AdmittedPlan) -> bool {
        let admitted = Arc::new(plan.clone());
        let mut complete = true;
        for target in &plan.targets {
            if self
                .sender
                .try_send(WorkItem {
                    admitted: Some(admitted.clone()),
                    identity: plan.identity.clone(),
                    target_id: target.id.clone(),
                })
                .is_err()
            {
                complete = false;
            }
        }
        if !complete {
            self.wake.notify_one();
        }
        complete
    }
}

pub struct Scheduler {
    source: Arc<dyn RecoverySource>,
    scheduler: cmaeg_execution::turns::routed_scheduler::Scheduler<WorkItem>,
    idle_sweep_max: Duration,
    handle_wake: Arc<Notify>,
    external_wake: Option<Arc<Notify>>,
}

impl Scheduler {
    pub fn new(
        source: Arc<dyn RecoverySource>,
        executor: Arc<dyn TargetExecutor>,
        config: ScheduleConfig,
    ) -> Result<(Self, ScheduleHandle), &'static str> {
        let executor: Arc<dyn TargetExecutor> = match source.start_measurement() {
            Some(measurement) => Arc::new(super::measured_executor::MeasuredExecutor {
                executor,
                measurement,
            }),
            None => executor,
        };
        let execute = Arc::new(move |work: WorkItem| -> BoxFuture<'static, Disposition> {
            let executor = Arc::clone(&executor);
            Box::pin(async move { executor.execute(&work).await })
        });
        let (scheduler, sender) =
            cmaeg_execution::turns::routed_scheduler::Scheduler::new(execute, config)?;
        let handle_wake = Arc::new(Notify::new());
        Ok((
            Self {
                source,
                scheduler,
                idle_sweep_max: config.sweep_delay,
                handle_wake: Arc::clone(&handle_wake),
                external_wake: None,
            },
            ScheduleHandle {
                sender,
                wake: handle_wake,
            },
        ))
    }

    pub fn with_idle_sweep_max(mut self, max: Duration) -> Self {
        self.idle_sweep_max = max;
        self
    }

    pub fn with_wake(mut self, wake: Arc<Notify>) -> Self {
        self.external_wake = Some(wake);
        self
    }

    pub fn with_failure_reporter(mut self, report: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.scheduler = self.scheduler.with_failure_reporter(report);
        self
    }

    pub async fn run(self, stop: watch::Receiver<bool>) -> ScheduleReport {
        let Self {
            source,
            scheduler,
            idle_sweep_max,
            handle_wake,
            external_wake,
        } = self;
        scheduler
            .run(stop, move |sender, config, stop| {
                scan(
                    source,
                    sender,
                    config,
                    stop,
                    idle_sweep_max,
                    handle_wake,
                    external_wake,
                )
            })
            .await
    }
}

async fn wait_wake(handle_wake: &Notify, external_wake: Option<&Notify>) {
    match external_wake {
        Some(external) => {
            tokio::select! {
                _ = handle_wake.notified() => {}
                _ = external.notified() => {}
            }
        }
        None => handle_wake.notified().await,
    }
}

async fn scan(
    source: Arc<dyn RecoverySource>,
    sender: mpsc::Sender<WorkItem>,
    config: ScheduleConfig,
    mut stop: watch::Receiver<bool>,
    idle_sweep_max: Duration,
    handle_wake: Arc<Notify>,
    external_wake: Option<Arc<Notify>>,
) {
    let mut cursor = None;
    let mut logs = LogLimit::default();
    let idle_max = idle_sweep_max.max(config.sweep_delay);
    let mut idle_delay = config.sweep_delay;
    loop {
        if *stop.borrow() {
            return;
        }
        let page = tokio::select! {
            biased;
            _ = stopped(&mut stop) => return,
            page = source.page(cursor.as_deref()) => page,
        };
        let delay = match page {
            Ok(page) => {
                logs.prune();
                for issue in &page.issues {
                    if issue.diagnostic.is_none() {
                        ScanError::new(issue.error.clone(), Stage::AdmissionScan, None)
                            .report(&mut logs);
                    }
                }
                let has_work = !page.plans.is_empty() || !page.issues.is_empty();
                for plan in page.plans {
                    for target in plan.targets {
                        let work = WorkItem {
                            admitted: None,
                            identity: plan.identity.clone(),
                            target_id: target.id,
                        };
                        tokio::select! {
                            biased;
                            _ = stopped(&mut stop) => return,
                            sent = sender.send(work) => if sent.is_err() { return; },
                        }
                    }
                }
                cursor = page.next_cursor;
                if cursor.is_some() {
                    idle_delay = config.sweep_delay;
                    config.page_delay
                } else if has_work || source.has_pending_repair() {
                    idle_delay = config.sweep_delay;
                    config.sweep_delay
                } else {
                    let current = idle_delay;
                    idle_delay = idle_delay.saturating_mul(2).min(idle_max);
                    current
                }
            }
            Err(error) => {
                // Preserve the current page after an outage. End-of-scan resets
                // guarantee inserts behind a prior cursor are discovered later.
                logs.prune();
                error.report_scan(&mut logs);
                idle_delay = config.sweep_delay;
                config.sweep_delay
            }
        };
        tokio::select! {
            biased;
            _ = stopped(&mut stop) => return,
            _ = wait_wake(&handle_wake, external_wake.as_deref()) => {
                idle_delay = config.sweep_delay;
            }
            _ = tokio::time::sleep(delay) => {}
        }
    }
}
