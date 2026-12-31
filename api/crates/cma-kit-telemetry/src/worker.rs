//! Local scheduler liveness and phase health. Success can include an idle scan.

use metrics::{Key, Label, Level, Metadata};
use observation::{GaugeEvent as Event, GaugeUpdate as Update};

mod initialize;
mod observation;
mod outcome;

pub use initialize::initialize;

#[cfg(verus_keep_ghost)]
include!("worker_spec.rs");

// Preserve the recorder metadata emitted by the original module.
const TARGET: &str = "cma::telemetry::worker";
static METADATA: Metadata<'static> = Metadata::new(TARGET, Level::INFO, Some(TARGET));

pub struct Worker(&'static str);

impl Worker {
    // formal: core — Increment liveness, construct the guard, then record its first heartbeat. | worker::observation::worker_start_plan
    pub fn start(name: &'static str) -> Self {
        let ([start, heartbeat], name) = observation::worker_start_plan(name);
        record_gauge(start, name);
        let worker = Self(name);
        record_gauge(heartbeat, name);
        worker
    }

    // formal: core — Record a clock sample as this worker's heartbeat. | worker::observation::worker_gauge_write
    pub fn heartbeat(&self) {
        record_gauge(Event::Heartbeat, self.0);
    }

    // formal: core — Set queued and then active for this worker. | worker::observation::worker_queue_plan
    pub fn queue(&self, queued: usize, active: usize) {
        for event in observation::worker_queue_plan(queued, active) {
            record_gauge(event, self.0);
        }
    }
}

impl Drop for Worker {
    // formal: core — Decrement liveness and clear both queue gauges without replacing the heartbeat. | worker::observation::worker_drop_plan
    fn drop(&mut self) {
        for event in observation::worker_drop_plan() {
            record_gauge(event, self.0);
        }
    }
}

// formal: core — Register and apply the selected update using the current recorder. | worker::observation::worker_gauge_write
fn record_gauge(event: Event, worker: &'static str) {
    let (name, label, value, update) = observation::worker_gauge_write(event, worker);
    let gauge = {
        let key = Key::from_parts(name, vec![Label::new(label, value)]);
        metrics::with_recorder(|recorder| recorder.register_gauge(&key, &METADATA))
    };
    match update {
        Update::Increment(amount) => gauge.increment(amount as f64),
        Update::Decrement(amount) => gauge.decrement(amount as f64),
        Update::Set(count) => gauge.set(count as f64),
        Update::Timestamp => gauge.set(super::timestamp()),
    }
}

// formal: core — Count every completion once, then apply the selected phase health update. | worker::outcome::completion_gauge
pub fn completed(worker: &'static str, phase: &'static str, outcome: &'static str) {
    let ((name, labels), amount) = outcome::completion_counter(worker, phase, outcome);
    let key = Key::from_parts(
        name,
        Vec::from(labels.map(|(key, value)| Label::new(key, value))),
    );
    metrics::with_recorder(|recorder| recorder.register_counter(&key, &METADATA)).increment(amount);
    if let Some((name, labels)) = outcome::completion_gauge(worker, phase, outcome) {
        let key = Key::from_parts(
            name,
            Vec::from(labels.map(|(key, value)| Label::new(key, value))),
        );
        metrics::with_recorder(|recorder| recorder.register_gauge(&key, &METADATA))
            .set(super::timestamp());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwinding_worker_clears_liveness_and_preserves_last_heartbeat() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let failure = std::panic::catch_unwind(|| {
                let worker = Worker::start("agent_commands");
                worker.queue(2, 1);
                panic!("scheduler stopped");
            });
            assert!(failure.is_err());
        });
        let text = handle.render();
        assert!(text.contains("cma_worker_alive{worker=\"agent_commands\"} 0"));
        assert!(text.contains("cma_worker_local_queued{worker=\"agent_commands\"} 0"));
        assert!(text.contains("cma_worker_heartbeat_timestamp_seconds{worker=\"agent_commands\"}"));
    }
}

#[cfg(test)]
#[test]
fn idle_scan_is_phase_health_without_claiming_business_progress() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        completed("sandbox_reconciliation", "execution", "idle");
        let before = handle.render();
        completed("sandbox_reconciliation", "execution", "error");
        let success = |text: &str| {
            text.lines()
                .find(|line| line.starts_with("cma_worker_phase_success_timestamp_seconds{"))
                .unwrap()
                .to_owned()
        };
        assert_eq!(success(&before), success(&handle.render()));
        assert!(!handle
            .render()
            .contains("cma_worker_progress_timestamp_seconds"));
    });
}
