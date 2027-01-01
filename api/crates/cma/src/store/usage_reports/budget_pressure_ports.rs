//! Bind reporting-pool pressure to the application MongoDB diagnostics.
use super::*;
use cma_usage::pool::pressure::{check_report_pressure, ReportCircuitOpening, ReportPoolPressure};
#[cfg(test)]
use cma_usage::REPORTING_HOLD_DEADLINE;
use mongodb::{
    event::{cmap::CmapEvent, EventHandler},
    options::ClientOptions,
};
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::{sync::atomic::AtomicU64, time::Instant};

pub(crate) use cma_usage::pool::pressure::track_report_pressure;

struct Pressure {
    pool: ReportPoolPressure,
    #[cfg(test)]
    circuit: Arc<AtomicU64>,
}

impl Pressure {
    // formal: no decision — Pass the provided atomic circuit to the empty Usage monitors.
    fn new(circuit: Arc<AtomicU64>) -> Self {
        Self {
            #[cfg(test)]
            circuit: Arc::clone(&circuit),
            pool: ReportPoolPressure::new(circuit),
        }
    }

    // formal: blocked — The MongoDB checkout callback passes the real key, clock sample and duration to report_checkout_pressure. | reporting_callback_preserves_pool_metrics_and_circuit_with_expiry
    fn checkout(&self, key: u64, duration: Duration, failed: bool, at: Instant) {
        #[cfg(test)]
        tracing::info!(
            reason = "checkout_sample",
            probe = true,
            client_key = Arc::as_ptr(&self.circuit) as usize as u64,
            connection_key = key,
            elapsed_ms = duration.as_millis() as u64,
            failed
        );
        self.pool
            .checkout(key, duration, failed, at, publish_circuit);
    }

    // formal: blocked — Return the driver connection key and sample its actual hold before report_hold_pressure. | allocation_interval_hold_slack_keeps_checkout_protection_and_cooldown
    fn returned(&self, key: u64, at: Instant) {
        self.pool.returned(
            key,
            at,
            |_elapsed| {
                #[cfg(test)]
                tracing::info!(
                    reason = "connection_hold_sample",
                    probe = true,
                    client_key = Arc::as_ptr(&self.circuit) as usize as u64,
                    connection_key = key,
                    elapsed_ms = _elapsed.as_millis() as u64
                );
            },
            publish_circuit,
        );
    }
}

// formal: no decision — Publish the supplied pressure event with the existing reporting metric labels.
fn publish_circuit(event: ReportCircuitOpening) {
    let ReportCircuitOpening {
        operation,
        reason,
        duration,
        failed,
        until,
    } = event;
    metrics::gauge!("cma_mongo_circuit_until_timestamp_seconds", "pool" => "reporting")
        .set(until as f64);
    metrics::counter!("cma_mongo_circuit_opened_total", "pool" => "reporting", "reason" => reason)
        .increment(1);
    super::super::mongo_diagnostics::output::send(
        super::super::mongo_diagnostics::output::Record::Circuit {
            operation,
            reason,
            elapsed_ms: duration.as_millis() as u64,
            failed,
        },
    );
}

// formal: blocked — Wire MongoDB event variants to report_checkout_pressure and report_hold_pressure after the original observers. | reporting_callback_preserves_pool_metrics_and_circuit_with_expiry
pub(super) fn observe(options: &mut ClientOptions, circuit: Arc<AtomicU64>) {
    metrics::gauge!("cma_mongo_circuit_until_timestamp_seconds", "pool" => "reporting").set(0);
    let pool_observer = super::super::mongo_latency::observer(options, "reporting");
    let pressure = Pressure::new(circuit);
    use super::super::mongo_latency::connection_key;
    let diagnostics = super::super::mongo_diagnostics::install(options, "reporting");
    options.cmap_event_handler = Some(EventHandler::callback(move |event: CmapEvent| {
        if let Some(diagnostics) = &diagnostics {
            diagnostics.cmap(&event);
        }
        pool_observer(event.clone());
        match event {
            CmapEvent::ConnectionCheckedOut(e) => pressure.checkout(
                connection_key(&e.address, e.connection_id),
                e.duration,
                false,
                Instant::now(),
            ),
            CmapEvent::ConnectionCheckoutFailed(e) => {
                pressure.checkout(0, e.duration, true, Instant::now())
            }
            CmapEvent::ConnectionCheckedIn(e) => {
                pressure.returned(connection_key(&e.address, e.connection_id), Instant::now())
            }
            CmapEvent::ConnectionClosed(e) => {
                pressure.returned(connection_key(&e.address, e.connection_id), Instant::now())
            }
            _ => {}
        }
    }));
}
// formal: blocked — Apply report_pressure_refuses to the atomic circuit and publish the rejected-request metric. | reporting_callback_preserves_pool_metrics_and_circuit_with_expiry
pub(super) fn check(circuit: &AtomicU64, at: u64) -> Result<()> {
    check_report_pressure(circuit, at, || {
        metrics::counter!("cma_mongo_circuit_rejections_total", "pool" => "reporting").increment(1);
    })
}

pub(crate) struct ReadTimer {
    start: Instant,
    operation: &'static str,
}
impl Drop for ReadTimer {
    fn drop(&mut self) {
        #[cfg(test)]
        tracing::info!(
            reason = "read_wall_sample",
            probe = true,
            operation = self.operation,
            elapsed_ms = self.start.elapsed().as_millis() as u64
        );
        tracing::debug!(
            operation = self.operation,
            elapsed_ms = self.start.elapsed().as_millis() as u64,
            "sandbox reporting database read"
        );
    }
}
impl ReportingStore {
    pub(crate) fn time_read(&self, operation: &'static str) -> Result<ReadTimer> {
        self.check_circuit(now())?;
        Ok(ReadTimer {
            start: Instant::now(),
            operation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reporting_callback_preserves_pool_metrics_and_circuit_with_expiry() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let circuit = Arc::new(AtomicU64::new(0));
            let mut options = ClientOptions::default();
            options.max_pool_size = Some(4);
            observe(&mut options, circuit.clone());
            let Some(EventHandler::Callback(callback)) = options.cmap_event_handler else {
                panic!("synchronous callback required");
            };
            let event = serde_json::from_value(serde_json::json!({ "reason": "timeout" })).unwrap();
            callback(CmapEvent::ConnectionCheckoutFailed(event));
            let until = circuit.load(Ordering::Relaxed);
            assert!(until > now());
            assert!(check(&circuit, until - 1).is_err());
            assert!(check(&circuit, until).is_ok());
            let text = handle.render();
            assert!(text.contains("cma_mongo_pool_events_total{pool=\"reporting\",operation=\"checkout\",outcome=\"failed\"} 1"));
            assert!(text.contains("cma_mongo_circuit_rejections_total{pool=\"reporting\"} 1"));
            assert!(text.contains(&format!(
                "cma_mongo_circuit_until_timestamp_seconds{{pool=\"reporting\"}} {until}"
            )));
        });
    }

    fn pressure() -> Pressure {
        super::super::super::mongo_diagnostics::output::initialize();
        Pressure::new(Arc::default())
    }
    #[test]
    fn multiple_bounded_reads_do_not_trip_the_individual_read_deadline() {
        let pressure = pressure();
        let start = Instant::now();
        for n in 0..10 {
            let at = start + Duration::from_millis(n * 600);
            pressure.checkout(1, Duration::from_millis(10), false, at);
            pressure.returned(1, at + Duration::from_millis(600));
        }
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        pressure.returned(1, start + Duration::from_secs(60));
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn allocation_interval_hold_slack_keeps_checkout_protection_and_cooldown() {
        let pressure = pressure();
        let start = Instant::now();
        for duration in [
            Duration::from_millis(2001),
            ALLOCATION_DB_DEADLINE,
            REPORTING_HOLD_DEADLINE,
        ] {
            pressure.checkout(1, Duration::from_millis(10), false, start);
            pressure.returned(1, start + duration);
            assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        }
        pressure.checkout(1, Duration::ZERO, false, start);
        pressure.returned(
            1,
            start + REPORTING_HOLD_DEADLINE + Duration::from_millis(1),
        );
        let until = pressure.circuit.swap(0, Ordering::Relaxed);
        assert!(until > now());
        assert!(matches!(
            check(&AtomicU64::new(until), until - 1),
            Err(MetricsError::Busy)
        ));
        assert!(check(&AtomicU64::new(until), until).is_ok());
        pressure.checkout(2, DB_DEADLINE + Duration::from_millis(1), false, start);
        assert!(pressure.circuit.swap(0, Ordering::Relaxed) > now());
        pressure.checkout(0, Duration::ZERO, true, start);
        assert!(pressure.circuit.load(Ordering::Relaxed) > now());
    }
    #[test]
    fn soft_checkout_spikes_recover_but_sustained_pressure_still_opens_circuit() {
        let pressure = pressure();
        let start = Instant::now();
        for n in 0..4 {
            let at = start + Duration::from_millis(n * 500);
            pressure.checkout(1, Duration::from_millis(252), false, at);
            pressure.checkout(1, Duration::from_millis(10), false, at);
        }
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        for n in 0..2 {
            pressure.checkout(
                1,
                Duration::from_millis(252),
                false,
                start + Duration::from_secs(10 + n),
            );
        }
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        // An expired streak cannot accumulate across unrelated traffic bursts.
        pressure.checkout(
            1,
            Duration::from_millis(252),
            false,
            start + Duration::from_secs(20),
        );
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        pressure.checkout(
            1,
            Duration::from_millis(252),
            false,
            start + Duration::from_secs(20),
        );
        assert_eq!(pressure.circuit.load(Ordering::Relaxed), 0);
        pressure.checkout(
            1,
            Duration::from_millis(252),
            false,
            start + Duration::from_secs(20),
        );
        assert!(pressure.circuit.load(Ordering::Relaxed) > now());
    }
    #[test]
    fn slow_individual_read_or_checkout_and_failed_checkout_still_open_circuit() {
        let pressure = pressure();
        let start = Instant::now();
        pressure.checkout(1, Duration::ZERO, false, start);
        pressure.returned(
            1,
            start + REPORTING_HOLD_DEADLINE + Duration::from_millis(1),
        );
        assert!(pressure.circuit.swap(0, Ordering::Relaxed) > now());
        pressure.checkout(2, DB_DEADLINE + Duration::from_millis(1), false, start);
        assert!(pressure.circuit.swap(0, Ordering::Relaxed) > now());
        pressure.checkout(0, Duration::ZERO, true, start);
        assert!(pressure.circuit.load(Ordering::Relaxed) > now());
    }
    #[test]
    fn genuine_pressure_is_diagnosed_rejected_and_recovers_at_expiry() {
        use super::super::tests::circuit_capture::Capture;
        use tracing_subscriber::prelude::*;
        for (reason, duration, failed) in [
            ("checkout_failed", Duration::from_millis(7), true),
            ("checkout_deadline", Duration::from_millis(2001), false),
            (
                "connection_hold_deadline",
                REPORTING_HOLD_DEADLINE + Duration::from_millis(1),
                false,
            ),
            ("sustained_slow_checkout", Duration::from_millis(251), false),
        ] {
            let pressure = pressure();
            let capture = Capture::default();
            let subscriber = tracing_subscriber::registry().with(capture.clone());
            tracing::subscriber::with_default(subscriber, || {
                let at = Instant::now();
                if reason == "connection_hold_deadline" {
                    pressure.checkout(1, Duration::ZERO, false, at);
                    pressure.returned(1, at + duration);
                } else {
                    for _ in 0..if reason == "sustained_slow_checkout" {
                        3
                    } else {
                        1
                    } {
                        pressure.checkout(1, duration, failed, at);
                    }
                }
            });
            let until = pressure.circuit.load(Ordering::Relaxed);
            assert!(until > now());
            assert!(matches!(
                check(&pressure.circuit, until - 1),
                Err(MetricsError::Busy)
            ));
            assert!(check(&pressure.circuit, until).is_ok());
            assert!(check(&pressure.circuit, until + 1).is_ok());
            let (count, event) = capture.snapshot();
            assert_eq!(count, 1);
            let event = event.unwrap();
            assert_eq!(event.reason, reason);
            assert_eq!(event.elapsed_ms, duration.as_millis() as u64);
            assert_eq!(event.failed, failed);
        }
    }
}
