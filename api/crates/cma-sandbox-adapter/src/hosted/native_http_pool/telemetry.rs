//! Pool-local RAII accounting. Labels describe fixed transport roles, never a
//! runtime. Deltas preserve independent pool contributions and cloned handles.
//! Slots include allocations retained by cancelled callers until their last
//! handle drops. Cached connections count retained idle senders, not a liveness
//! probe. Busy counts exclusive checkouts, including connection setup; waiting
//! counts pending connection-lock acquisitions. Neither counts request permits.
//! The production composition has one native pool per process. The pools gauge
//! exposes additional same-role pools instead of silently overwriting them.
use super::native_http_telemetry_policy::{checkout_outcome, pool_metric_role};
pub use super::native_http_telemetry_policy::{Gauge, Outcome};
use crate::hosted_native_http_lane::NativeHttpLane;
use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Reserve,
    Exhausted,
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    Gauge(Gauge, i64),
    Checkout(NativeHttpLane, Outcome, Duration),
    Refused(NativeHttpLane, RuntimeWorkloadClass, Refusal),
}
pub trait Observer: Send + Sync {
    // formal: blocked — Publish the actual counter, gauge or timing event. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn record(&self, event: Event);
}

struct Metrics {
    role: &'static str,
    gauges: [metrics::Gauge; 7],
    checkouts: [[metrics::Counter; 4]; 4],
    waits: [[metrics::Histogram; 4]; 4],
    refusals: [[[metrics::Counter; 2]; 3]; 4],
}
impl Metrics {
    // formal: blocked — Initialize counts or publish the original pool capacity. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn new(role: &'static str) -> Self {
        let gauges = [Gauge::Pools, Gauge::Capacity, Gauge::Reserve, Gauge::Slots,
            Gauge::CachedConnections, Gauge::Busy, Gauge::Waiting].map(|kind| {
            let gauge = metrics::gauge!("cma_adapter_native_http_pool", "pool" => role, "kind" => kind.label());
            gauge.increment(0.0);
            gauge
        });
        let lanes = ["close_agent", "control", "ownership", "status"];
        let outcomes = [
            Outcome::Fresh,
            Outcome::Reused,
            Outcome::Retired,
            Outcome::Cancelled,
        ];
        Self {
            role,
            gauges,
            checkouts: lanes.map(|lane| outcomes.map(|outcome| metrics::counter!(
                "cma_adapter_native_http_checkouts_total", "pool" => role, "lane" => lane, "outcome" => outcome.label()))),
            waits: lanes.map(|lane| outcomes.map(|outcome| metrics::histogram!(
                "cma_adapter_native_http_checkout_wait_seconds", "pool" => role, "lane" => lane, "outcome" => outcome.label()))),
            refusals: lanes.map(|lane| ["ordinary", "continuity", "control"].map(|class| ["reserve", "exhausted"].map(|reason| metrics::counter!(
                "cma_adapter_native_http_refusals_total", "pool" => role, "lane" => lane, "class" => class, "reason" => reason)))),
        }
    }
}
impl Observer for Metrics {
    // formal: blocked — Publish the actual counter, gauge or timing event. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn record(&self, event: Event) {
        match event {
            Event::Gauge(kind, delta) => self.gauges[kind as usize].increment(delta as f64),
            Event::Checkout(lane, outcome, elapsed) => {
                self.checkouts[lane as usize][outcome as usize].increment(1);
                self.waits[lane as usize][outcome as usize].record(elapsed.as_secs_f64());
            }
            Event::Refused(lane, class, reason) => {
                self.refusals[lane as usize][class as usize][reason as usize].increment(1);
                tracing::debug!(
                    pool = self.role,
                    ?lane,
                    ?class,
                    ?reason,
                    "Native HTTP pool refused admission"
                );
            }
        }
    }
}

pub struct Pool {
    observer: Arc<dyn Observer>,
    reserve: usize,
    limit: usize,
}
impl Pool {
    // formal: blocked — Create the same metric role selected by the checked role rule. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn metrics(native: bool, limit: usize, reserve: usize) -> Arc<Self> {
        Self::new(
            Arc::new(Metrics::new(pool_metric_role(native))),
            limit,
            reserve,
        )
    }
    // formal: blocked — Initialize counts or publish the original pool capacity. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn new(observer: Arc<dyn Observer>, limit: usize, reserve: usize) -> Arc<Self> {
        observer.record(Event::Gauge(Gauge::Pools, 1));
        observer.record(Event::Gauge(Gauge::Capacity, limit as i64));
        observer.record(Event::Gauge(Gauge::Reserve, reserve as i64));
        Arc::new(Self {
            observer,
            limit,
            reserve,
        })
    }
    // formal: blocked — Increment the original gauge for the lifetime of its guard. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn guard(self: &Arc<Self>, kind: Gauge) -> Guard {
        self.observer.record(Event::Gauge(kind, 1));
        Guard {
            pool: self.clone(),
            kind,
        }
    }
    // formal: blocked — Observe one waiting checkout with the original initial state. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn waiting(self: &Arc<Self>, lane: NativeHttpLane) -> Checkout {
        Checkout {
            waiting: Some(self.guard(Gauge::Waiting)),
            pool: self.clone(),
            lane,
            started: Instant::now(),
            elapsed: None,
            outcome: None,
        }
    }
    // formal: blocked — Publish the exact refusal observations. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn refused(&self, lane: NativeHttpLane, class: RuntimeWorkloadClass, reason: Refusal) {
        self.observer.record(Event::Refused(lane, class, reason));
    }
}
impl Drop for Pool {
    // formal: blocked — Balance the original observation or record checked checkout completion. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn drop(&mut self) {
        self.observer.record(Event::Gauge(Gauge::Pools, -1));
        self.observer
            .record(Event::Gauge(Gauge::Capacity, -(self.limit as i64)));
        self.observer
            .record(Event::Gauge(Gauge::Reserve, -(self.reserve as i64)));
    }
}
pub struct Guard {
    pool: Arc<Pool>,
    kind: Gauge,
}
impl Drop for Guard {
    // formal: blocked — Balance the original observation or record checked checkout completion. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn drop(&mut self) {
        self.pool.observer.record(Event::Gauge(self.kind, -1));
    }
}
pub struct Checkout {
    waiting: Option<Guard>,
    pool: Arc<Pool>,
    lane: NativeHttpLane,
    started: Instant,
    elapsed: Option<Duration>,
    outcome: Option<Outcome>,
}
impl Checkout {
    // formal: blocked — Capture elapsed waiting and promote the guard from waiting to busy. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    pub fn acquired(&mut self) -> Guard {
        self.elapsed = Some(self.started.elapsed());
        self.waiting.take();
        self.pool.guard(Gauge::Busy)
    }
    // formal: no decision — Store the original completed checkout outcome.
    pub fn finish(&mut self, outcome: Outcome) {
        self.outcome = Some(outcome);
    }
}
impl Drop for Checkout {
    // formal: blocked — Balance the original observation or record checked checkout completion. | Metrics observer, Arc or monotonic clock | Preserve the original event order, role and cancellation observation. | native_http_telemetry::pool_reports_real_counts_outcome_and_cancellation
    fn drop(&mut self) {
        self.pool.observer.record(Event::Checkout(
            self.lane,
            checkout_outcome(self.outcome),
            self.elapsed.unwrap_or_else(|| self.started.elapsed()),
        ));
    }
}
