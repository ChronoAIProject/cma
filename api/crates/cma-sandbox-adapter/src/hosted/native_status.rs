//! Checks for status on the original native Runtime and its retained Pod.

use cma_runtime_wire::wire::ResponseFrame;
use cma_sandbox_contract::agent_sandbox::model_pod_binding::PodBinding;

use super::provider_http_policy::{control_http_status, ControlStatus};
use crate::agent_sandbox::runtime_recovery::same_retained_binding;

pub use super::native_status_policy::{native_status_identity_bound, native_status_reuse_allowed};

// formal: core — Check the original retained Pod identity including IP family and all incarnation fields. | agent_sandbox::runtime_recovery_policy::retained_pod_binding_matches
pub fn native_status_pod_matches(current: &PodBinding, expected: &PodBinding) -> bool {
    same_retained_binding(current, expected)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeStatusReplyError {
    Refused,
    Invalid,
}

// formal: blocked — Check original HTTP status before decoding the Runtime response. | HTTP status and Serde JSON decoder | Apply control_http_status, then keep the actual ResponseFrame or the parse refusal. | native_status::refused_status_precedes_body_decoding
pub fn decode_native_status(
    status: http::StatusCode,
    bytes: &[u8],
) -> Result<ResponseFrame, NativeStatusReplyError> {
    if control_http_status(status.as_u16()) != ControlStatus::Success {
        return Err(NativeStatusReplyError::Refused);
    }
    serde_json::from_slice(bytes).map_err(|_| NativeStatusReplyError::Invalid)
}
