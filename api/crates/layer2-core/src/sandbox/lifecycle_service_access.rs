use super::lifecycle_execution_support::invalid_execution;
use super::{
    RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxModelError, SandboxStatus,
};
use crate::profiles::content_digest;
use crate::seconds_from_rfc3339;

impl Sandbox {
    pub fn needs_service_access_credential(&self) -> bool {
        let floor = self.credential.service_access_generation_floor();
        floor > 0
            && self
                .credential
                .current
                .as_ref()
                .is_none_or(|current| current.generation <= floor)
    }

    /// Publish a confirmed live delivery under the store's captured-generation guard.
    pub fn complete_live_credential_delivery(
        &mut self,
        runtime: &RuntimeBinding,
        authority: &SandboxCredentialAuthority,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.status != SandboxStatus::Active
            || self.runtime.as_ref() != Some(runtime)
            || runtime
                .provision_generation
                .is_none_or(|generation| generation == 0)
            || self.credential.key_generation != authority.generation
            || content_digest(&self.credential.effective_reaches())
                .map_err(|_| invalid_execution())?
                != authority.grant_fingerprint
        {
            return Err(invalid_execution());
        }
        if self.credential.pending.is_none() && self.credential.current.as_ref() == Some(authority)
        {
            return Ok(());
        }
        let previous = self
            .credential
            .current
            .as_ref()
            .ok_or_else(invalid_execution)?;
        if self.credential.pending.as_ref() != Some(authority)
            || previous.provider_key_id == authority.provider_key_id
            || seconds_from_rfc3339(&at)
                .zip(seconds_from_rfc3339(&self.updated_at))
                .is_none_or(|(at, updated)| at < updated)
        {
            return Err(invalid_execution());
        }

        let mut next = self.clone();
        next.credential
            .queue_revoke(previous.provider_key_id.clone(), at.clone());
        next.credential.current = next.credential.pending.take();
        next.updated_at = at;
        next.revision = next.revision.checked_add(1).ok_or_else(invalid_execution)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
}
