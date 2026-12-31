use cma_types::{seconds_from_rfc3339, SandboxId};

use super::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_rotation_spec.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxImageRotationRequest {
    pub sandbox_id: SandboxId,
    pub requested_at: String,
    pub expected_runtime_version: String,
}

#[doc(hidden)]
// formal: blocked — The RFC3339 parser supplies the timestamp observation. | image_rotation_fields_rule
pub fn validate_image_rotation_request(
    request: &SandboxImageRotationRequest,
) -> Result<(), SandboxStoreError> {
    check_image_rotation_fields(
        request.sandbox_id.as_str(),
        seconds_from_rfc3339(&request.requested_at),
        &request.expected_runtime_version,
    )
}

/// A rotation needs a nonblank Sandbox ID and a parsed request time.
/// The chosen version is nonblank and limited to 512 UTF-8 bytes.
#[allow(clippy::needless_as_bytes, reason = "Use the UTF-8 byte length in the proof")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_rotation_fields_rule(id, time, version, result)))]
pub fn check_image_rotation_fields(
    id: &str,
    time: Option<u64>,
    version: &str,
) -> Result<(), SandboxStoreError> {
    if !id.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    ) || time.is_none()
        || !version.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
            |scalar: char| !scalar.is_whitespace(),
        )
        || version.as_bytes().len() > 512
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox maintenance request is invalid",
        ));
    }
    Ok(())
}
