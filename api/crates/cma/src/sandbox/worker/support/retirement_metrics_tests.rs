use super::*;

#[test]
fn retirement_exhaustion_counter_skips_a_committed_last_agent_wake() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();

    metrics::with_local_recorder(&recorder, || {
        record_retirement_exhaustion(SandboxTransactionOutcome::RetirementMadeDue);
        assert!(!handle
            .render()
            .contains("cma_sandbox_retirement_retry_exhausted_total"));
        record_retirement_exhaustion(SandboxTransactionOutcome::Applied);
    });

    assert!(handle
        .render()
        .lines()
        .any(|line| line == "cma_sandbox_retirement_retry_exhausted_total 1"));
}
