use std::future::Future;

use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::reopen_diagnostics::Trace;

pub(super) async fn measure_ready_readback(
    traces: &[Trace],
    readback: impl Future<Output = Result<bool, SandboxStoreError>>,
) -> Result<bool, SandboxStoreError> {
    // An error from the commit can follow a durable write. Time its read-back
    // separately so the write response cannot be mistaken for the final result.
    let timings: Vec<_> = traces
        .iter()
        .map(|trace| trace.phase("parent_ready_readback"))
        .collect();
    let result = readback.await;
    let outcome = match &result {
        Ok(true) => "ok",
        Ok(false) => "state_mismatch",
        Err(_) => "read_error",
    };
    for timing in timings {
        timing.finish(outcome);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::agent_scheduler::DiagnosticOutput;

    #[tokio::test]
    async fn ready_readback_records_each_publisher_attempt_and_preserves_result() {
        for (expected, outcome) in [
            (Ok(true), "ok"),
            (Ok(false), "state_mismatch"),
            (
                Err(SandboxStoreError::Unavailable(
                    "synthetic store detail".into(),
                )),
                "read_error",
            ),
        ] {
            let logs = DiagnosticOutput::default();
            let _subscriber =
                tracing::subscriber::set_default(logs.subscriber(true, crate::DEFAULT_LOG_FILTER));
            let traces = [
                Trace::new(uuid::Uuid::new_v4(), "publisher"),
                Trace::new(uuid::Uuid::new_v4(), "publisher"),
            ];
            let result = measure_ready_readback(&traces, async {
                tokio::task::yield_now().await;
                assert!(logs.events().is_empty());
                expected.clone()
            })
            .await;
            assert_eq!(result, expected);
            let events = logs.events();
            assert_eq!(events.len(), traces.len());
            for (event, trace) in events.iter().zip(traces) {
                let fields = &event["fields"];
                assert_eq!(fields["phase"], "parent_ready_readback");
                assert_eq!(fields["role"], "publisher");
                assert_eq!(fields["attempt_id"], trace.attempt().to_string());
                assert_eq!(fields["outcome"], outcome);
                for key in ["start_us", "end_us"] {
                    assert!(!fields[key].is_null());
                }
                assert!(!event.to_string().contains("synthetic store detail"));
            }
        }
    }
}
