//! Stored runtime version check and admitted replacement request.

use serde::{Deserialize, Serialize};

use crate::retained_runtime_records::RetainedRuntimeTransition;
use crate::typed_failure::TypedFailure;
use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRuntimeUpdateState {
    pub checked_at: String,
    pub observed_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<SandboxRuntimeUpdateRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRuntimeUpdateRequest {
    pub target_version: String,
    pub requested_at: String,
    pub automatic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_transition: Option<Box<RetainedRuntimeTransition>>,
}

impl SandboxRuntimeUpdateRequest {
    // formal: open — Prove either retained terminal time makes the request terminal.
    pub fn is_terminal(&self) -> bool {
        self.completed_at.is_some() || self.failed_at.is_some()
    }
}

impl SandboxRuntimeUpdateState {
    // formal: open — Prove the exact timestamp and mutually exclusive terminal evidence rules.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if seconds_from_rfc3339(&self.checked_at).is_none()
            || !valid_version(&self.observed_version)
        {
            return Err(invalid());
        }
        if let Some(request) = &self.request {
            if !valid_version(&request.target_version)
                || seconds_from_rfc3339(&request.requested_at).is_none()
                || [
                    &request.started_at,
                    &request.completed_at,
                    &request.failed_at,
                ]
                .into_iter()
                .flatten()
                .any(|at| seconds_from_rfc3339(at).is_none())
                || (request.completed_at.is_some()
                    && (request.started_at.is_none()
                        || request.failure.is_some()
                        || request.failed_at.is_some()))
                || (request.failed_at.is_some()
                    && (request.started_at.is_none()
                        || request.failure.is_none()
                        || request.completed_at.is_some()))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

// formal: open — Prove the exact retained version byte and character constraints.
pub fn valid_version(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}
fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_update")
}
