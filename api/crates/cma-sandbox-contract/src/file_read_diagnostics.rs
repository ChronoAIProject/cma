//! Request-scoped file-read diagnostic vocabulary, independent of logging and authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_read_diagnostics_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Authorization,
    RuntimeStatus,
    HomeBeforeStatus,
    HomeAfterStatus,
    RuntimeRead,
    ReadBinding,
    ReadBindingReused,
    ReadPolicy,
    ReceiptValidation,
    StatusEndpoint,
    ReadEndpoint,
    StatusControl,
    ReadControl,
    StatusPostValidation,
    FinalFence,
}

impl Stage {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_read_stage_label(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Authorization => "auth",
            Self::RuntimeStatus => "runtime_status",
            Self::HomeBeforeStatus => "home_before_status",
            Self::HomeAfterStatus => "home_after_status",
            Self::RuntimeRead => "runtime_read",
            Self::ReadBinding => "read_binding",
            Self::ReadBindingReused => "read_binding_reused",
            Self::ReadPolicy => "read_policy",
            Self::ReceiptValidation => "receipt_validation",
            Self::StatusEndpoint => "status_endpoint",
            Self::ReadEndpoint => "read_endpoint",
            Self::StatusControl => "status_control",
            Self::ReadControl => "read_control",
            Self::StatusPostValidation => "status_post_validation",
            Self::FinalFence => "final_fence",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Error,
    Cancelled,
}

impl Outcome {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_read_outcome_label(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TransportPhase {
    Endpoint,
    Control,
}

mod scope;
pub use scope::{measure, measure_by_result, scope, transport};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FileReadTransport {
    Status,
    Read,
    Other,
}

// Rule — Only the actual file-read and status transports receive diagnostic labels.
#[cfg_attr(verus_keep_ghost, verus_spec(stage =>
    ensures file_read_transport_stage_rule(operation, phase, stage),
))]
pub fn file_read_transport_stage(
    operation: FileReadTransport,
    phase: TransportPhase,
) -> Option<Stage> {
    match (operation, phase) {
        (FileReadTransport::Status, TransportPhase::Endpoint) => Some(Stage::StatusEndpoint),
        (FileReadTransport::Read, TransportPhase::Endpoint) => Some(Stage::ReadEndpoint),
        (FileReadTransport::Status, TransportPhase::Control) => Some(Stage::StatusControl),
        (FileReadTransport::Read, TransportPhase::Control) => Some(Stage::ReadControl),
        (FileReadTransport::Other, _) => None,
    }
}

// Rule — Convert the observed elapsed microseconds without wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(micros =>
    ensures file_read_elapsed_rule(observed, micros),
))]
pub fn file_read_elapsed_micros(observed: u128) -> u64 {
    if observed > u64::MAX as u128 {
        u64::MAX
    } else {
        observed as u64
    }
}

// Rule — Record completion only for the successfully returned result.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures file_read_outcome_rule(result, outcome),
))]
pub fn file_read_result_outcome<T, E>(result: &Result<T, E>) -> Outcome {
    if result.is_ok() {
        Outcome::Completed
    } else {
        Outcome::Error
    }
}
