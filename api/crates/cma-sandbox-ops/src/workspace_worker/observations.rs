use std::future::Future;

use layer3_adapter::workspace_prepare_observation::{observe, Code, Observation, Stage};

use super::observation_rules::{
    workspace_observation_capture, workspace_observation_or, WorkspaceObservationCapture,
};

pub const INSPECTION_FAILURE: Observation = Observation {
    stage: Stage::RuntimeInspection,
    code: Code::Local,
    wire_retryable: None,
};

pub const INVALID_RECEIPT: Observation = Observation {
    stage: Stage::ReceiptValidation,
    code: Code::InvalidReceipt,
    wire_retryable: None,
};

// formal: core — The adapter's Stage and Observation types supply the typed fallback fields. | workspace_worker::observation_rules::workspace_observation_or
pub fn rpc_failure_observation(reported: Option<Observation>, stage: Stage) -> Observation {
    workspace_observation_or(
        reported,
        Observation {
            stage,
            code: Code::Unknown,
            wire_retryable: None,
        },
    )
}

// formal: blocked — Observe the provider call under the configured diagnostic scope. | Tokio task-local observation and Future::await | workspace_observation_capture proves that the enable flag opens the scope exactly when enabled. | workspace_observations::prepare_observation_preserves_the_future_result_with_either_setting
pub async fn observe_prepare_rpc<T>(
    enabled: bool,
    call: impl Future<Output = T>,
) -> (T, Option<Observation>) {
    match workspace_observation_capture(enabled) {
        WorkspaceObservationCapture::Observe => observe(call).await,
        WorkspaceObservationCapture::PassThrough => (call.await, None),
    }
}
