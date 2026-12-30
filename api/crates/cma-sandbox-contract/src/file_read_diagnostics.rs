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

#[derive(Clone, Copy)]
pub enum TransportPhase {
    Endpoint,
    Control,
}
