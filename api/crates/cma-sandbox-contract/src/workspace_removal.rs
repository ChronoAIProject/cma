//! Live boot-correlated Workspace removal evidence.
//!
//! A historical receipt alone cannot rule out a restored Workspace directory.

use cma_runtime_wire::{
    runtime_failure::WireValueError,
    runtime_status::{RuntimeStatus, RuntimeStatusRequest},
    workspace::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest},
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod validation;

use validation::{
    accepts_removal_request, matches_removal_observation, same_workspace_writer,
    supports_removal_protocol, RemovalWriter,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORKSPACE_REMOVAL_PROTOCOL: u8 = 1;

/// A live supervisor's support for guarded completed replay and final Workspace
/// reconciliation after restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRemovalSupport {
    pub runtime: RuntimeStatus,
    pub protocol_version: u8,
}

impl WorkspaceRemovalSupport {
    // formal: core — Keep an invalid live runtime refusal before checking removal protocol support. | workspace_removal::validation::supports_removal_protocol
    pub fn validate_for(&self, request: &RuntimeStatusRequest) -> Result<(), WireValueError> {
        self.runtime.validate_for(request)?;
        if !supports_removal_protocol(self.protocol_version) {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Transport authority is outside the canonical removal digest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorkspaceRemovalRequest {
    pub runtime: RuntimeStatus,
    pub request: WorkspaceRemoveRequest,
}

impl WorkspaceRemovalRequest {
    // formal: core — Validate the live runtime before checking readiness and exact removal identity. | Wire runtime and digest | Use the actual current digest check, original readiness flags and canonical request fields. | workspace_removal::validation::accepts_removal_request
    pub fn validate(&self) -> Result<(), WireValueError> {
        self.runtime.validate_for(&self.runtime_request())?;
        if !accepts_removal_request(
            self.runtime.installation_ready,
            self.runtime.credential_ready,
            self.runtime.restore_pending,
            self.request.operation_id.as_bytes(),
            self.request.workspace_id.as_bytes(),
            || self.request.has_valid_sha256(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: no decision — Copy the exact retained runtime identity into the Wire query.
    pub fn runtime_request(&self) -> RuntimeStatusRequest {
        RuntimeStatusRequest {
            sandbox_id: self.runtime.sandbox_id.clone(),
            generation: self.runtime.generation,
            home_identity: self.runtime.home_identity.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRemovalOutcome {
    CurrentlyAbsent,
    /// The old operation is complete and a successor now owns the name.
    /// This acknowledgement supplies only historical completion evidence.
    SuccessorPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRemovalObservation {
    pub runtime: RuntimeStatus,
    pub receipt: WorkspaceRemoveReceipt,
    pub outcome: WorkspaceRemovalOutcome,
}

impl WorkspaceRemovalObservation {
    // formal: core — Validate both original runtime reads before requiring the writer and receipt to match together. | Workspace removal evidence | Compare the exact live writer and all three original receipt fields. | workspace_removal::validation::matches_removal_observation
    pub fn validate_for(&self, request: &WorkspaceRemovalRequest) -> Result<(), WireValueError> {
        request.validate()?;
        self.runtime.validate_for(&request.runtime_request())?;
        if !matches_removal_observation(
            writer(&self.runtime),
            writer(&request.runtime),
            (
                &self.receipt.operation_id,
                &self.receipt.request_sha256,
                &self.receipt.workspace_id,
            ),
            (
                &request.request.operation_id,
                &request.request.request_sha256,
                &request.request.workspace_id,
            ),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Compare writer identity and readiness independently of sibling process counts.
// formal: core — Compare the actual runtime identities and readiness from both observations. | workspace_removal::validation::same_workspace_writer
pub fn same_runtime_writer(left: &RuntimeStatus, right: &RuntimeStatus) -> bool {
    same_workspace_writer(writer(left), writer(right))
}

// formal: no decision — Borrow the original writer coordinates and copy the readiness flags.
fn writer(runtime: &RuntimeStatus) -> RemovalWriter<'_> {
    RemovalWriter {
        sandbox_id: &runtime.sandbox_id,
        generation: runtime.generation,
        home_identity: &runtime.home_identity,
        boot_id: &runtime.boot_id,
        installation_ready: runtime.installation_ready,
        credential_ready: runtime.credential_ready,
        restore_pending: runtime.restore_pending,
    }
}

// formal: no decision — Construct the existing exact removal-evidence rejection.
fn invalid() -> WireValueError {
    WireValueError::Rejected("Workspace removal evidence does not prove the exact current runtime and canonical operation".into())
}
