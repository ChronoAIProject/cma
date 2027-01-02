//! Reporting-pool pressure state shared by the checkout and return callbacks.
use std::{
    cell::Cell,
    collections::HashMap,
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::{
    now,
    report_pressure_rules::{
        report_checkout_pressure, report_circuit_deadline, report_circuit_publication,
        report_hold_pressure, report_pressure_refuses, report_track_checkout, ReportPressureCause,
        ReportTrackCheckout,
    },
    sandbox_metrics::{MetricsError, Result},
    REPORTING_HOLD_DEADLINE,
};

use super::DB_DEADLINE;

pub struct ReportCircuitOpening {
    pub operation: &'static str,
    pub reason: &'static str,
    pub duration: Duration,
    pub failed: bool,
    pub until: u64,
}

pub struct ReportPoolPressure {
    circuit: Arc<AtomicU64>,
    checked_out: Mutex<HashMap<u64, Instant>>,
    slow_checkouts: Mutex<(u8, Option<Instant>)>,
}

impl ReportPoolPressure {
    // formal: no decision — Store the provided circuit and initialize the two empty monitors.
    pub fn new(circuit: Arc<AtomicU64>) -> Self {
        Self {
            circuit,
            checked_out: Mutex::new(HashMap::new()),
            slow_checkouts: Mutex::new((0, None)),
        }
    }

    // formal: core — Bind the real checkout sample, failure and protected map count to the pressure plan. | report_pressure_rules::report_checkout_pressure
    pub fn checkout(
        &self,
        connection: u64,
        duration: Duration,
        failed: bool,
        at: Instant,
        publish: impl FnOnce(ReportCircuitOpening),
    ) {
        if matches!(
            report_track_checkout(failed, None),
            ReportTrackCheckout::ReadCount
        ) {
            let mut pending = self
                .checked_out
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if matches!(
                report_track_checkout(failed, Some(pending.len())),
                ReportTrackCheckout::Insert
            ) {
                pending.insert(connection, at);
            }
        }
        let cause = {
            let mut streak = self
                .slow_checkouts
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let gap = streak
                .1
                .map(|last| at.saturating_duration_since(last).as_nanos());
            let plan = report_checkout_pressure(
                streak.0,
                gap,
                duration.as_nanos(),
                DB_DEADLINE.as_nanos(),
                failed,
            );
            *streak = (plan.streak, plan.keep_sample.then_some(at));
            plan.cause
        };
        if let Some(cause) = cause {
            let reason = match cause {
                ReportPressureCause::CheckoutFailed => "checkout_failed",
                ReportPressureCause::CheckoutDeadline => "checkout_deadline",
                ReportPressureCause::SustainedSlowCheckout => "sustained_slow_checkout",
            };
            self.open("checkout", reason, duration, failed, publish);
        }
    }

    // formal: core — Remove the observed connection and compare the elapsed hold against the original deadline. | report_pressure_rules::report_hold_pressure
    pub fn returned(
        &self,
        connection: u64,
        at: Instant,
        observe: impl FnOnce(Duration),
        publish: impl FnOnce(ReportCircuitOpening),
    ) {
        let checkout = self
            .checked_out
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&connection);
        if let Some(checkout) = checkout {
            let duration = at.saturating_duration_since(checkout);
            observe(duration);
            if report_hold_pressure(
                Some(duration.as_nanos()),
                REPORTING_HOLD_DEADLINE.as_nanos(),
            ) {
                self.open(
                    "connection_hold",
                    "connection_hold_deadline",
                    duration,
                    false,
                    publish,
                );
            }
        }
    }

    // formal: core — Map the actual clock and previous atomic deadline under the original publication lock. | report_pressure_rules::report_circuit_publication
    fn open(
        &self,
        operation: &'static str,
        reason: &'static str,
        duration: Duration,
        failed: bool,
        publish: impl FnOnce(ReportCircuitOpening),
    ) {
        let _publication = self
            .slow_checkouts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let sampled_at = now();
        let deadline = report_circuit_deadline(sampled_at).unwrap_or_else(|| sampled_at + 30);
        let previous = self.circuit.fetch_max(deadline, Ordering::Relaxed);
        let until = report_circuit_publication(previous, deadline);
        publish(ReportCircuitOpening {
            operation,
            reason,
            duration,
            failed,
            until,
        });
    }
}

tokio::task_local! {
    static REPORT_PRESSURE: Cell<bool>;
}

// formal: blocked — Tokio's task-local scope reports whether this future ran the circuit refusal selected by report_pressure_refuses. | pool_pressure_boundary::only_the_rejected_task_marks_pressure_and_recovers_at_the_cutoff
pub async fn track_report_pressure<T>(work: impl Future<Output = T>) -> (T, bool) {
    REPORT_PRESSURE
        .scope(Cell::new(false), async {
            let result = work.await;
            (result, REPORT_PRESSURE.with(Cell::get))
        })
        .await
}

// formal: core — Read the actual circuit deadline and mark the active task only on the proved rejection. | report_pressure_rules::report_pressure_refuses
pub fn check_report_pressure(circuit: &AtomicU64, at: u64, rejected: impl FnOnce()) -> Result<()> {
    if report_pressure_refuses(circuit.load(Ordering::Relaxed), at) {
        let _ = REPORT_PRESSURE.try_with(|flag| flag.set(true));
        rejected();
        Err(MetricsError::Busy)
    } else {
        Ok(())
    }
}
