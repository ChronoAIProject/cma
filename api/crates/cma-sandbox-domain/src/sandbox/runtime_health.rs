//! Bind observed process identity to durable Sandbox and home authority.

use crate::sandbox::ProviderRequest;

use cma_runtime_wire::runtime_status::{RuntimeStatus, RuntimeStatusRequest};

use super::{RuntimeBinding, Sandbox, SandboxModelError};

pub mod rules;
use rules::{
    boot_binding_matches, boot_record, observed_process, BootObservation, BootRecord,
    ObservedProcess,
};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Refuse foreign observations; false identifies a replaced supervisor.
    // formal: core — Check the record, then pass the credential state, the identity and both boots. | sandbox::runtime_health::rules::observed_process
    pub fn runtime_process_matches(
        &self,
        observed: &RuntimeStatus,
    ) -> Result<bool, SandboxModelError> {
        self.validate()?;
        let binding = self.runtime.as_ref();
        observed_process(ObservedProcess {
            credential_delivered: self.credential.delivered,
            credential_ready: observed.credential_ready,
            agent_processes: observed.agent_processes,
            identity_matches: self
                .expected_runtime()
                .map(|expected| observed.validate_for(&expected).is_ok()),
            recorded_boot: binding.and_then(|binding| binding.boot_id.as_deref()),
            observed_boot: &observed.boot_id,
        })
        .ok_or_else(invalid)
    }

    // formal: no decision — Name the Sandbox, the generation of its runtime and the identity of its home, when all are known.
    fn expected_runtime(&self) -> Option<RuntimeStatusRequest> {
        let home = self.lifecycle.home.as_ref()?.attachment()?;
        Some(RuntimeStatusRequest {
            sandbox_id: self.id.to_string(),
            generation: self.runtime.as_ref()?.provision_generation?,
            home_identity: home.identity().ok()?,
        })
    }

    /// Adopt an initial observation once, under the caller's exact DB revision.
    /// A newer observation can never overwrite an already recorded process.
    // formal: core — Pass the process check of the expected binding, both times and the revision, then store the boot. | sandbox::runtime_health::rules::boot_record
    pub fn record_runtime_boot(
        &mut self,
        expected: &RuntimeBinding,
        observed: &RuntimeStatus,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let record = boot_record(BootObservation {
            same_process: self.runtime_process_matches_for_binding(expected, observed)?,
            at: cma_types::seconds_from_rfc3339(&at),
            updated_at: cma_types::seconds_from_rfc3339(&self.updated_at),
            recorded: expected.boot_id.is_some(),
            revision: self.revision,
        })
        .ok_or_else(invalid)?;
        let BootRecord::Write { revision } = record else {
            return Ok(());
        };
        let mut next = self.clone();
        next.runtime.as_mut().ok_or_else(invalid)?.boot_id = Some(observed.boot_id.clone());
        next.revision = revision;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
    // formal: core — Validate the observed process only when the original retained binding matches. | sandbox::runtime_health::rules::boot_binding_matches
    fn runtime_process_matches_for_binding(
        &self,
        expected: &RuntimeBinding,
        observed: &RuntimeStatus,
    ) -> Result<Option<bool>, SandboxModelError> {
        boot_binding_matches(self.runtime.as_ref(), expected)
            .then(|| self.runtime_process_matches(observed))
            .transpose()
    }
}

// formal: no decision — Name the refused field.
const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_process")
}
