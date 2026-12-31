//! Register the supplied workers before their first observation.

use metrics::{Key, Label};

use super::METADATA;

#[cfg(test)]
use super::{completed, Worker};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("initialize_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitialWrite {
    Gauge,
    Counter,
}

pub type InitialMetric = (&'static str, InitialWrite, Option<&'static str>);

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_initialization_rule(worker, result.0, result.1@)))]
pub fn worker_initialization(worker: &'static str) -> (&'static str, [InitialMetric; 7]) {
    use InitialWrite::{Counter, Gauge};

    (
        worker,
        [
            ("cma_worker_alive", Gauge, None),
            ("cma_worker_execution_available", Gauge, None),
            ("cma_worker_restarts_total", Counter, None),
            ("cma_worker_heartbeat_timestamp_seconds", Gauge, None),
            (
                "cma_worker_phase_success_timestamp_seconds",
                Gauge,
                Some("discovery"),
            ),
            (
                "cma_worker_phase_success_timestamp_seconds",
                Gauge,
                Some("execution"),
            ),
            (
                "cma_worker_phase_success_timestamp_seconds",
                Gauge,
                Some("reconciliation"),
            ),
        ],
    )
}

type MetricLabel = (&'static str, &'static str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialObservation {
    pub name: &'static str,
    pub worker: MetricLabel,
    pub phase: Option<MetricLabel>,
    pub write: InitialWrite,
    pub value: u64,
}

// Rule — Carry the original instrument, worker and optional phase with a zero-valued update.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_observation_rule(worker, metric, result)))]
pub fn initial_observation(worker: &'static str, metric: InitialMetric) -> InitialObservation {
    let (name, write, phase) = metric;
    let phase = match phase {
        Some(phase) => Some(("phase", phase)),
        None => None,
    };
    InitialObservation {
        name,
        worker: ("worker", worker),
        phase,
        write,
        value: 0,
    }
}

// formal: blocked — metrics::Key and metrics::with_recorder apply worker_initialization and initial_observation with the original recorder metadata. | worker_initialization_records_supplied_workers_at_zero
pub fn initialize(workers: &[&'static str]) {
    for &worker in workers {
        let (worker, metrics) = worker_initialization(worker);
        for metric in metrics {
            let observation = initial_observation(worker, metric);
            let labels: Vec<_> = std::iter::once(observation.worker)
                .chain(observation.phase)
                .map(|(key, value)| Label::new(key, value))
                .collect();
            let key = Key::from_parts(observation.name, labels);
            metrics::with_recorder(|recorder| match observation.write {
                InitialWrite::Gauge => recorder
                    .register_gauge(&key, &METADATA)
                    .set(observation.value as f64),
                InitialWrite::Counter => recorder
                    .register_counter(&key, &METADATA)
                    .absolute(observation.value),
            });
        }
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
