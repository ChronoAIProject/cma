//! Exact retained-home authority selected before replacement runtime I/O.

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::{Sandbox, SandboxLifecycleMetadata, SandboxModelError};

pub use cma_sandbox_domain::home_recovery_records::{SandboxHomeRecovery, SandboxRecoveryPause};

impl
    cma_sandbox_domain::home_recovery_records::HomeRecoverySource<
        layer3_adapter::agent_sandbox::NativePoolClaimRequest,
    > for Sandbox
{
    fn retained_home(&self) -> Option<&super::SandboxHome> {
        self.lifecycle.home.as_deref()
    }

    fn generation_high_water(&self) -> u64 {
        self.lifecycle.runtime_generation_high_water
    }
}

impl SandboxLifecycleMetadata {
    pub(super) fn select_home_recovery(
        &self,
    ) -> Result<Option<Box<SandboxHomeRecovery>>, SandboxModelError> {
        let Some(home) = &self.home else {
            return Ok(None);
        };
        let attachment = home.attachment().ok_or_else(invalid)?;
        if self.runtime_generation_high_water == 0 {
            return Err(invalid());
        }
        Ok(Some(Box::new(SandboxHomeRecovery {
            home_identity: attachment.identity().map_err(|_| invalid())?,
            // An unlaunched Revive can reserve a generation without replacing
            // the stopped provider member that still owns the home.
            source_generation: self
                .suspended_runtime
                .as_ref()
                .and_then(|binding| binding.provision_generation)
                .unwrap_or(self.runtime_generation_high_water),
            resume_pause: None,
        })))
    }
}

impl Sandbox {
    /// New owner work supersedes a pause interrupted by runtime loss. Persist this
    /// with the admission so a recovery worker cannot publish that obsolete pause.
    pub fn cancel_recovery_pause(&mut self, at: &str) -> Result<bool, SandboxModelError> {
        self.validate()?;
        if self
            .retained_home_recovery()
            .is_none_or(|source| source.resume_pause.is_none())
        {
            return Ok(false);
        }
        if crate::seconds_from_rfc3339(at).is_none()
            || crate::seconds_from_rfc3339(at) < crate::seconds_from_rfc3339(&self.updated_at)
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        next.lifecycle
            .home_recovery
            .as_mut()
            .ok_or_else(invalid)?
            .resume_pause = None;
        next.revision = next.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at.into();
        next.last_activity_at = at.into();
        next.validate()?;
        *self = next;
        Ok(true)
    }

    pub fn retained_home_recovery(&self) -> Option<&SandboxHomeRecovery> {
        self.lifecycle.home_recovery.as_deref()
    }

    /// Qualify the exact retained Home before the numbered Revive dispatch.
    pub fn verify_revive_home(
        &self,
        verified: &SandboxHomeRecovery,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || self.in_flight_operation() != Some(lease)
            || self.retained_home_recovery() != Some(verified)
        {
            return Err(invalid());
        }
        self.require_unpublished_runtime_quiescence()?;
        verified.validate_for(self)
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}

#[cfg(test)]
#[path = "home_recovery_tests.rs"]
mod tests;
