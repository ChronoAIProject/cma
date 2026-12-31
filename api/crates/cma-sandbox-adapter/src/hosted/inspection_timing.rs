//! Call-local, payload-free observations; timing never supplies runtime authority.
use std::{future::Future, time::Instant};

pub use super::inspection_timing_policy::inspection_trace_fields;

struct Phase<'a> {
    sandbox_id: &'a str,
    phase: &'static str,
    started: Instant,
    fields: (bool, bool),
}

impl Drop for Phase<'_> {
    // formal: no decision — Send the existing fields and elapsed monotonic timestamp to tracing.
    fn drop(&mut self) {
        let (completed, succeeded) = self.fields;
        tracing::info!(
            target: "layer3_adapter::hosted::inspection_timing",
            sandbox_id = self.sandbox_id,
            phase = self.phase,
            elapsed_ms = self.started.elapsed().as_millis(),
            completed,
            succeeded,
            "Native runtime inspection phase ended"
        );
    }
}

// formal: core — Time the original future and report completed and successful from its observed Result tag. | hosted::inspection_timing_policy::inspection_trace_fields
pub async fn measure<T, E>(
    sandbox_id: &str,
    phase: &'static str,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut timing = Phase {
        sandbox_id,
        phase,
        started: Instant::now(),
        fields: inspection_trace_fields(None),
    };
    let result = operation.await;
    timing.fields = inspection_trace_fields(Some(result.is_ok()));
    result
}
