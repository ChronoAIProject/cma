//! Exact retained-home authority selected before replacement runtime I/O.

use cma_sandbox_domain::home_recovery::{home_recovery_valid, revive_holds_home};
use cma_sandbox_domain::retained_home_validation::attachment_evidence;
use serde::{Deserialize, Serialize};

use super::lifecycle::ActiveOpLease;
use super::{Sandbox, SandboxLifecycleMetadata, SandboxModelError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRecovery {
    pub home_identity: String,
    pub source_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_pause: Option<SandboxRecoveryPause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRecoveryPause {
    pub notice: Option<String>,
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

impl SandboxHomeRecovery {
    // formal: blocked — Check the recorded attachment, source generation and pause notice against the present Home. | cross-crate call | Use attachment_evidence to map identity decoding failure to absence, then pass the recorded identity, original optional observation, source generation and notice to home_recovery_valid. | sandbox::unpublished_recovery_stalled_tests::no_agent_stalled_revival_preserves_source_and_reservation_high_water
    pub fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        let attached = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment_evidence(attachment.identity()));
        let notice = self
            .resume_pause
            .as_ref()
            .and_then(|pause| pause.notice.as_deref());
        if home_recovery_valid(
            &self.home_identity,
            attached.as_deref(),
            self.source_generation,
            sandbox.lifecycle.runtime_generation_high_water,
            notice,
        ) {
            Ok(())
        } else {
            Err(invalid())
        }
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
    // formal: blocked — Require the held Revive and its recorded Home, then a stopped unpublished runtime and a valid Home. | cross-crate call | cma_sandbox_domain::home_recovery::revive_holds_home qualifies the actual lease and Home before unpublished-runtime and Home validation. | sandbox::home_recovery::tests::recovery_uses_disk_even_when_a_completed_older_archive_exists
    pub fn verify_revive_home(
        &self,
        verified: &SandboxHomeRecovery,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if !revive_holds_home(
            lease.op_kind,
            lease.phase,
            (self.in_flight_operation(), lease),
            (self.retained_home_recovery(), verified),
            |held, given| held == given,
            |recorded, given| recorded == given,
        ) {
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
