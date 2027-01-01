use super::super::sweep_rules::{
    sweep_discovery_outcome, sweep_failure_outcome, sweep_status, SweepOutcome, SweepStatus,
};
use super::*;
use cma_kit_telemetry::worker::{completed, Worker};
use tokio::{sync::watch, task::JoinHandle};

const NAME: &str = "resource_revocations";

impl<Host: SweepHost> RevocationSweep<Host> {
    /// Composition supplies a dedicated activity only after policy readiness.
    // formal: core — Preserve the host watchdog and readiness precedence, with the original shutdown race. | super::super::sweep_rules::sweep_status
    pub fn spawn_supervised(
        mut self,
        shutdown: watch::Receiver<bool>,
        activity: Host::Activity,
    ) -> JoinHandle<()> {
        self.activity = Some(activity.clone());
        Host::supervise(
            self,
            activity,
            shutdown,
            |sweep, activity, shutdown| {
                Box::pin(async move {
                    if sweep.telemetry.is_none() {
                        sweep.telemetry = Some(Worker::start(NAME));
                    }
                    loop {
                        let signalled = *shutdown.borrow();
                        let connected = signalled || shutdown.has_changed().is_ok();
                        let waiting = match sweep_status(
                            signalled,
                            connected,
                            sweep.in_flight.len(),
                            OPERATION_CONCURRENCY,
                            sweep.discovering,
                        ) {
                            SweepStatus::Shutdown => break,
                            SweepStatus::Slots => "execution_slots",
                            SweepStatus::Discovering => "discovery",
                            SweepStatus::Idle => "idle_scan",
                        };
                        Host::waiting(&activity, SCAN_INTERVAL, waiting);
                        sweep.telemetry.as_ref().unwrap().heartbeat();
                        sweep.observe_queue();
                        let event = tokio::select! {
                            biased;
                            _ = cma_auth::shutdown::signalled(shutdown.clone()) => break,
                            event = sweep.next() => event,
                        };
                        Host::scheduled(&activity);
                        match event {
                            SweepEvent::Discovered { count, .. } => {
                                completed(NAME, "discovery", label(sweep_discovery_outcome(count)));
                            }
                            SweepEvent::DiscoveryFailed(error) => {
                                completed(NAME, "discovery", "error");
                                tracing::warn!(?error, "Revocation discovery remains incomplete");
                            }
                            SweepEvent::Reconciled { operation, result } => {
                                report(&operation, &result)
                            }
                            SweepEvent::Waiting => {}
                            SweepEvent::SchedulingStopped => break,
                        }
                    }
                })
            },
            |sweep| {
                Box::pin(async move {
                    for (operation, result) in sweep.shutdown().await {
                        report(&operation, &result);
                    }
                })
            },
        )
    }
}

// formal: core — Preserve original progress and distinguish unknown completion in failure telemetry. | super::super::sweep_rules::sweep_failure_outcome
fn report(operation: &wire::Digest, result: &ExecutionResult<Progress>) {
    let outcome = match result {
        Ok(Progress::Effective) => SweepOutcome::Effective,
        Ok(Progress::Pending {
            completed,
            total,
            deadline_exceeded,
            failures,
        }) => {
            tracing::info!(
                operation = %operation.as_str(), completed, total, deadline_exceeded,
                failures = failures.len(), "Revocation remains pending"
            );
            SweepOutcome::Pending
        }
        Err(error) => {
            tracing::warn!(operation = %operation.as_str(), ?error, "Revocation reconciliation incomplete");
            sweep_failure_outcome(matches!(error, ExecutionError::Unknown))
        }
    };
    completed(NAME, "reconciliation", label(outcome));
}

// formal: no decision — Project each checked report variant to its existing metric label.
fn label(outcome: SweepOutcome) -> &'static str {
    match outcome {
        SweepOutcome::Idle => "idle",
        SweepOutcome::Effective => "ok",
        SweepOutcome::Pending => "pending",
        SweepOutcome::Error => "error",
        SweepOutcome::Unknown => "unknown",
    }
}
