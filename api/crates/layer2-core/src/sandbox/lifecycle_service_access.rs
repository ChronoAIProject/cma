use super::lifecycle::{MajorOpKind, OpExecPhase};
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

    /// Match the credential scope recorded by numbered Revive admission.
    pub fn revive_credential_scope_digest(&self) -> Result<String, SandboxModelError> {
        let credential = &self.credential;
        content_digest(&(
            &credential.source,
            credential.effective_reaches(),
            credential.selected_connection(),
            credential.service_access_generation_floor(),
        ))
        .map_err(|_| invalid_execution())
    }

    /// Check a managed replacement against the admission and the issued
    /// custody record before publishing its verified receiver receipt.
    pub fn validate_replacement_service_access_credential(
        &self,
        authority: &SandboxCredentialAuthority,
        issued: &SandboxCredentialAuthority,
        admitted_scope_sha256: &str,
        now_ms: i64,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let lease = self.in_flight_operation().ok_or_else(invalid_execution)?;
        let now = u64::try_from(now_ms).map_err(|_| invalid_execution())? / 1_000;
        let deadline =
            u64::try_from(lease.deadline_at_ms).map_err(|_| invalid_execution())? / 1_000;
        if self.status != SandboxStatus::Reviving
            || lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || now_ms >= lease.deadline_at_ms
            || !self.credential.source.is_managed()
            || self.credential.pending.is_some()
            || self.credential.next_generation() != Some(authority.generation)
            || authority != issued
            || self.revive_credential_scope_digest()? != admitted_scope_sha256
            || seconds_from_rfc3339(&authority.issued_at).is_none_or(|issued| issued > now)
            || seconds_from_rfc3339(&authority.expires_at).is_none_or(|expires| expires <= deadline)
        {
            return Err(invalid_execution());
        }
        if self
            .credential
            .current
            .as_ref()
            .is_some_and(|current| current.provider_key_id == authority.provider_key_id)
        {
            return Err(invalid_execution());
        }
        let mut next = self.credential.clone();
        next.key_generation = authority.generation;
        next.current = Some(authority.clone());
        next.delivered = true;
        if !next.validate() {
            return Err(invalid_execution());
        }
        Ok(())
    }

    /// Record replacement service authority for the bound runtime during Revive.
    pub fn replace_lifecycle_service_access_credential(
        &mut self,
        authority: SandboxCredentialAuthority,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !self.needs_service_access_credential()
            || self.credential.pending.is_some()
            || self.credential.next_generation() != Some(authority.generation)
            || self.runtime.as_ref().is_none_or(|runtime| {
                runtime.provision_generation != Some(self.lifecycle.runtime_generation_high_water)
                    || self.lifecycle.runtime_generation_high_water == 0
            })
            || self.in_flight_operation().is_none_or(|lease| {
                lease.op_kind != MajorOpKind::ReviveSandbox
                    || lease.phase != OpExecPhase::Executing
                    || lease.owner_member != holder
                    || lease.op_fence != fence
            })
            || seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid_execution());
        }
        let mut next = self.clone();
        if let Some(previous) = next.credential.current.take() {
            if previous.provider_key_id == authority.provider_key_id {
                return Err(invalid_execution());
            }
            next.credential
                .queue_revoke(previous.provider_key_id, at.clone());
        }
        next.credential.key_generation = authority.generation;
        next.credential.current = Some(authority);
        next.credential.delivered = true;
        next.work.reset_schedule(at.clone());
        next.updated_at = at;
        next.revision = next.revision.checked_add(1).ok_or_else(invalid_execution)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
}
