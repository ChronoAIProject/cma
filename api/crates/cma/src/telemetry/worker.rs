//! Local scheduler liveness and phase health. Success can include an idle scan.
pub(crate) use cma_kit_telemetry::worker::{completed, Worker};

const WORKERS: [&str; 8] = [
    "launches",
    "agent_commands",
    "sandbox_commands",
    "agents",
    "sandboxes",
    "workspaces",
    "sandbox_reconciliation",
    "agent_capacity_recovery",
];

pub(super) fn initialize() {
    for worker in WORKERS {
        metrics::gauge!("cma_worker_alive", "worker" => worker).set(0);
        metrics::gauge!("cma_worker_execution_available", "worker" => worker).set(0);
        metrics::counter!("cma_worker_restarts_total", "worker" => worker).absolute(0);
        metrics::gauge!("cma_worker_heartbeat_timestamp_seconds", "worker" => worker).set(0);
        for phase in ["discovery", "execution", "reconciliation"] {
            metrics::gauge!("cma_worker_phase_success_timestamp_seconds", "worker" => worker, "phase" => phase).set(0);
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
