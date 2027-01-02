//! Bind observed process identity to durable Sandbox and home authority.

use layer3_adapter::{RuntimeStatus, RuntimeStatusRequest};

use super::{RuntimeBinding, Sandbox, SandboxModelError};

impl Sandbox {
    /// Refuse foreign observations; false identifies a replaced supervisor.
    // formal: blocked — Validate the legacy Sandbox and attached Home, then execute the selected actual runtime request and process comparison. | Sandbox validation, Home identity and Wire observation | Exact persisted Sandbox, generation and attached Home bind the request before its validated boot is compared. | sandbox::runtime_health::tests::foreign_home_generation_and_malformed_status_cannot_authorize_a_process
    pub fn runtime_process_matches(
        &self,
        observed: &RuntimeStatus,
    ) -> Result<bool, SandboxModelError> {
        use cma_operation_runner::fenced_timeout::create_workspace_process::{
            workspace_process_home, workspace_process_match, workspace_process_open,
            workspace_process_request, WorkspaceProcessError, WorkspaceProcessHome,
        };
        let binding = workspace_process_open(
            self.validate(),
            self.credential.delivered,
            observed.credential_ready,
            observed.agent_processes,
            self.runtime.as_ref(),
        )
        .map_err(|error| match error {
            WorkspaceProcessError::Model(error) => error,
            WorkspaceProcessError::Invalid => invalid(),
        })?;
        let home = workspace_process_home(
            self.id.as_str(),
            binding.provision_generation,
            self.lifecycle.home.as_ref().and_then(|home| home.attachment()),
        )
        .ok_or_else(invalid)?;
        let request = workspace_process_request(WorkspaceProcessHome {
            sandbox: home.sandbox,
            generation: home.generation,
            home: home.home.identity(),
        })
        .ok_or_else(invalid)?;
        let validation = observed.validate_for(&RuntimeStatusRequest {
            sandbox_id: request.sandbox.to_owned(),
            generation: request.generation,
            home_identity: request.home,
        });
        workspace_process_match(validation, binding.boot_id.as_deref(), &observed.boot_id)
            .ok_or_else(invalid)
    }

    /// Adopt an initial observation once, under the caller's exact DB revision.
    /// A newer observation can never overwrite an already recorded process.
    pub fn record_runtime_boot(
        &mut self,
        expected: &RuntimeBinding,
        observed: &RuntimeStatus,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if self.runtime.as_ref() != Some(expected)
            || !self.runtime_process_matches(observed)?
            || crate::seconds_from_rfc3339(&at).is_none()
            || crate::seconds_from_rfc3339(&at) < crate::seconds_from_rfc3339(&self.updated_at)
        {
            return Err(invalid());
        }
        if expected.boot_id.is_some() {
            return Ok(());
        }
        let mut next = self.clone();
        next.runtime.as_mut().ok_or_else(invalid)?.boot_id = Some(observed.boot_id.clone());
        next.revision = next.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_process")
}

#[cfg(test)]
#[path = "runtime_health_tests.rs"]
mod tests;
