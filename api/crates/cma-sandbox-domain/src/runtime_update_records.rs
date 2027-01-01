//! Stored runtime version check and admitted replacement request.

use serde::{Deserialize, Serialize};

use crate::first_message_shape::valid_first_message_text;
use crate::retained_runtime_records::RetainedRuntimeTransition;
use crate::typed_failure::TypedFailure;
use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_update_records_spec.rs");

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
    // formal: core — Either retained completion or failure timestamp ends the request. | runtime_update_records::terminal_request
    pub fn is_terminal(&self) -> bool {
        terminal_request(self.completed_at.as_deref(), self.failed_at.as_deref())
    }
}

impl SandboxRuntimeUpdateState {
    // formal: core — Check the exact retained version, timestamps and mutually exclusive terminal evidence. | runtime_update_records::valid_update_state
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let request = self.request.as_ref().map(|request| UpdateObservation {
            target: &request.target_version,
            requested: &request.requested_at,
            started: request.started_at.as_deref(),
            completed: request.completed_at.as_deref(),
            failed: request.failed_at.as_deref(),
            failure: request.failure.as_ref(),
        });
        valid_update_state(&self.checked_at, &self.observed_version, request)
    }
}

/// Accept a nonblank retained version of at most 512 bytes with no control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_runtime_version_rule(value, valid)))]
pub fn valid_version(value: &str) -> bool {
    valid_first_message_text(value, 512)
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (c <= '\u{1f}' || '\u{7f}' <= c <= '\u{9f}')))]
            |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UpdateObservation<'a> {
    pub target: &'a str,
    pub requested: &'a str,
    pub started: Option<&'a str>,
    pub completed: Option<&'a str>,
    pub failed: Option<&'a str>,
    pub failure: Option<&'a TypedFailure>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_request_rule(completed, failed, result)))]
pub fn terminal_request(completed: Option<&str>, failed: Option<&str>) -> bool {
    completed.is_some() || failed.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_update_state_rule(
    checked, version, request, result
)))]
pub fn valid_update_state(
    checked: &str,
    version: &str,
    request: Option<UpdateObservation<'_>>,
) -> Result<(), SandboxModelError> {
    let invalid = SandboxModelError::InvalidValue { field: "sandbox.runtime_update" };
    if seconds_from_rfc3339(checked).is_none() || !valid_version(version) {
        return Err(invalid);
    }
    if let Some(request) = request {
        if !valid_version(request.target)
            || seconds_from_rfc3339(request.requested).is_none()
            || matches!(request.started, Some(at) if seconds_from_rfc3339(at).is_none())
            || matches!(request.completed, Some(at) if seconds_from_rfc3339(at).is_none())
            || matches!(request.failed, Some(at) if seconds_from_rfc3339(at).is_none())
            || (request.completed.is_some()
                && (request.started.is_none() || request.failure.is_some() || request.failed.is_some()))
            || (request.failed.is_some()
                && (request.started.is_none() || request.failure.is_none() || request.completed.is_some()))
        {
            return Err(invalid);
        }
    }
    Ok(())
}
