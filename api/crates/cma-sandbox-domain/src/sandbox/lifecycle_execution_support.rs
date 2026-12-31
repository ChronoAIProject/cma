use crate::sandbox::ProviderRequest;
use cma_types::seconds_from_rfc3339;

use super::{RuntimeBinding, Sandbox, SandboxModelError};
use crate::lifecycle::{MajorOpKind, OpExecPhase};

const MAX_RUNTIME_ID_BYTES: usize = 512;
const MAX_RUNTIME_VERSION_BYTES: usize = 512;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn apply_claimed<T>(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
        at: String,
        mutate: impl FnOnce(&mut Sandbox<Request>) -> Result<T, SandboxModelError>,
    ) -> Result<T, SandboxModelError> {
        self.require_lifecycle_authority(holder, fence)?;
        if seconds_from_rfc3339(&ready_at).is_none() || seconds_from_rfc3339(&at).is_none() {
            return Err(invalid_execution());
        }
        let expected_revision = self.revision.checked_add(1).ok_or_else(invalid_execution)?;
        let mut next = self.clone();
        let result = mutate(&mut next)?;
        if next.operation_lease() != self.operation_lease() {
            return Err(invalid_execution());
        }
        if next.in_flight_operation().is_some() {
            next.work.reset_schedule(ready_at);
        } else {
            next.work.settle(ready_at);
        }
        if next.revision == self.revision {
            next.revision = expected_revision;
        } else if next.revision != expected_revision {
            return Err(invalid_execution());
        }
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(result)
    }

    pub fn require_lifecycle_claim(&self) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.in_flight_operation().is_none_or(|lease| {
            lease.phase != OpExecPhase::Executing
                || !matches!(
                    lease.op_kind,
                    MajorOpKind::PauseSandbox
                        | MajorOpKind::ReviveSandbox
                        | MajorOpKind::UpdateSandboxImage
                )
        }) {
            return Err(invalid_execution());
        }
        Ok(())
    }

    pub fn require_lifecycle_authority(
        &self,
        holder: &str,
        fence: u64,
    ) -> Result<(), SandboxModelError> {
        self.require_lifecycle_claim()?;
        if self
            .in_flight_operation()
            .is_none_or(|lease| lease.owner_member != holder || lease.op_fence != fence)
        {
            return Err(invalid_execution());
        }
        Ok(())
    }
}

pub fn valid_runtime_binding(binding: &RuntimeBinding, at: &str) -> bool {
    binding.valid_boot_id()
        && binding.runtime_id.trim() == binding.runtime_id
        && !binding.runtime_id.is_empty()
        && binding.runtime_id.len() <= MAX_RUNTIME_ID_BYTES
        && !binding.runtime_id.chars().any(char::is_control)
        && binding.runtime_version.trim() == binding.runtime_version
        && !binding.runtime_version.is_empty()
        && binding.runtime_version.len() <= MAX_RUNTIME_VERSION_BYTES
        && !binding.runtime_version.chars().any(char::is_control)
        && binding.bound_at == at
        && seconds_from_rfc3339(&binding.bound_at).is_some()
}

pub const fn invalid_execution() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.lifecycle.execution")
}
