//! Local Home Backup expiry scheduling, with custody of tasks kept by the supervisor.

use std::{sync::Arc, time::Duration};

use tokio::{sync::watch, task::JoinSet, time};

use crate::expiry_supervision_rules::{
    expiry_child_warning, expiry_pending_work, expiry_stop_children, expiry_supervision_report,
    expiry_supervision_stop, expiry_supervision_timing, ExpiryObservation,
};
use crate::ExpiryWorker;

/// Preserve the application's activity guard and telemetry lifetime across each attempt.
pub trait ExpirySupervision: Clone + Send + 'static {
    type Telemetry: Send;
    type Reconciliation: Send;

    fn start_telemetry(&self) -> Self::Telemetry;
    fn heartbeat(&self, telemetry: &Self::Telemetry);
    fn waiting(&self, interval: Duration, phase: &'static str);
    fn scheduled(&self);
    fn reconciliation(&self) -> Self::Reconciliation;
    fn completed(&self, phase: &'static str, outcome: &'static str);
    fn warn(&self, message: &'static str);
}

// formal: blocked — Tokio watch, interval and JoinSet consume expiry_supervision_timing, expiry_pending_work, expiry_supervision_stop and expiry_child_warning. The parent still owns the task set. | expiry_supervision_boundary::expiry_scheduler_keeps_one_child_and_timing
pub async fn run(
    worker: &Arc<ExpiryWorker>,
    tasks: &mut JoinSet<()>,
    activity: impl ExpirySupervision,
    mut shutdown: watch::Receiver<bool>,
) {
    let telemetry = activity.start_telemetry();
    let timing = expiry_supervision_timing();
    let interval = Duration::from_secs(timing.tick_seconds);
    let mut tick = time::interval(interval);
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    loop {
        let pending = expiry_pending_work(tasks.len());
        activity.waiting(interval, pending.phase);
        activity.heartbeat(&telemetry);
        if expiry_supervision_stop(Some(*shutdown.borrow())) {
            break;
        }
        tokio::select! {
            result = shutdown.changed() => {
                let observed = result.ok().map(|()| *shutdown.borrow());
                if expiry_supervision_stop(observed) {
                    break;
                }
            }
            result = tasks.join_next(), if pending.join_child => {
                if let Some(warning) = expiry_child_warning(result) {
                    activity.warn(warning);
                }
            }
            _ = tick.tick() => {
                if pending.spawn_child {
                    tasks.spawn(reconcile(worker.clone(), activity.clone(), timing.burst_attempts));
                }
            }
        }
        activity.scheduled();
    }
}

// formal: blocked — Tokio timeout and JoinSet consume expiry_supervision_timing and expiry_stop_children for bounded shutdown. | expiry_supervision_boundary::expiry_drain_aborts_only_after_timeout
pub async fn drain(tasks: &mut JoinSet<()>) {
    let timing = expiry_supervision_timing();
    let result = time::timeout(Duration::from_secs(timing.drain_seconds), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    if expiry_stop_children(result) {
        tasks.shutdown().await;
    }
}

// formal: blocked — Async worker ports return inventory and execution observations to expiry_supervision_report. The caller supplies the proved attempt budget. | expiry_supervision_boundary::expiry_reports_keep_inventory_failure_and_stop_on_idle
async fn reconcile(worker: Arc<ExpiryWorker>, activity: impl ExpirySupervision, attempts: usize) {
    let _phase = activity.reconciliation();
    let result = worker.reconcile_orphan_page().await.map_err(|_| ());
    if !publish(&activity, ExpiryObservation::Inventory(result)) {
        return;
    }
    for _ in 0..attempts {
        let result = worker.reconcile_one().await.map_err(|_| ());
        if !publish(&activity, ExpiryObservation::Reconciliation(result)) {
            break;
        }
    }
}

// formal: core — Apply the metric and warning chosen for the original worker observation in order, then return its continuation flag. | expiry_supervision_rules::expiry_supervision_report
fn publish(activity: &impl ExpirySupervision, observation: ExpiryObservation) -> bool {
    let report = expiry_supervision_report(observation);
    if let Some(metric) = &report.metric {
        activity.completed(metric.phase, metric.outcome);
    }
    if let Some(warning) = report.warning {
        activity.warn(warning);
    }
    report.continue_burst
}
