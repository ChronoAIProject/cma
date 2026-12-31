use super::lifecycle_execution_support::invalid_execution;
use super::service_access::{
    live_service_delivery_runtime_matches, route_live_service_delivery,
    service_access_request_time_valid, service_access_rotation_required, LiveServiceDelivery,
};
use super::{RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxModelError};
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::ProviderRequest;
use cma_types::content_digest;
use cma_types::seconds_from_rfc3339;

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: core — Use the existing approved floor and the observed generation. | sandbox::service_access::rules::service_access_rotation_required
    pub fn needs_service_access_credential(&self) -> bool {
        service_access_rotation_required(
            self.credential.service_access_generation_floor(),
            self.credential
                .current
                .as_ref()
                .map(|current| current.generation),
        )
    }

    /// Publish a confirmed live delivery under the store's captured-generation guard.
    pub fn complete_live_credential_delivery(
        &mut self,
        runtime: &RuntimeBinding,
        authority: &SandboxCredentialAuthority,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !live_service_delivery_runtime_matches(
            self.status,
            self.runtime.as_ref(),
            runtime,
            self.credential.key_generation,
            authority.generation,
        ) || content_digest(&self.credential.effective_reaches())
            .map_err(|_| invalid_execution())?
            != authority.grant_fingerprint
        {
            return Err(invalid_execution());
        }
        let previous = match route_live_service_delivery(
            self.credential.current.as_ref(),
            self.credential.pending.as_ref(),
            authority,
        ) {
            LiveServiceDelivery::Refuse => return Err(invalid_execution()),
            LiveServiceDelivery::Replay => return Ok(()),
            LiveServiceDelivery::Install { previous } => previous,
        };
        if !service_access_request_time_valid(
            seconds_from_rfc3339(&at),
            seconds_from_rfc3339(&self.updated_at),
        ) {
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
