use super::lifecycle_execution_support::invalid_execution;
use super::service_access::{
    live_service_delivery_runtime_matches, revive_credential_generation_allowed,
    revive_service_access_authority_matches, route_scoped_live_service_delivery,
    service_access_request_time_valid, service_access_rotation_required, LiveServiceDelivery,
};
use super::{RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxModelError};
use crate::credential::{apply_live_credential_delivery, apply_revive_credential_replacement};
use crate::provision::apply_revive_credential_schedule;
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
    // formal: core — Route the original runtime and computed scope through the checked guards, then apply the verified candidate writes and validate before publication. | sandbox::service_access::rules::route_scoped_live_service_delivery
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
        ) {
            return Err(invalid_execution());
        }
        let fingerprint =
            content_digest(&self.credential.effective_reaches()).map_err(|_| invalid_execution())?;
        let previous = match route_scoped_live_service_delivery(
            &fingerprint,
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
        if !apply_live_credential_delivery(
            &mut next.credential.current,
            &mut next.credential.pending,
            &mut next.credential.revoke_debt,
            &mut next.updated_at,
            &mut next.revision,
            previous.provider_key_id.clone(),
            at,
        ) {
            return Err(invalid_execution());
        }
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Record replacement service authority for the bound runtime during Revive.
    // formal: core — Require exact Revive custody, then apply the checked credential and scheduling writes to the candidate before validating it. | credential::revocation_debt::apply_revive_credential_replacement
    pub fn replace_lifecycle_service_access_credential(
        &mut self,
        authority: SandboxCredentialAuthority,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !revive_credential_generation_allowed(
            self.credential.service_access_generation_floor(),
            self.credential
                .current
                .as_ref()
                .map(|current| current.generation),
            self.credential.pending.is_some(),
            self.credential.key_generation,
            authority.generation,
        ) || !revive_service_access_authority_matches(
            self.runtime.as_ref(),
            self.lifecycle.runtime_generation_high_water,
            self.in_flight_operation().map(crate::lease::ActiveOpLease::observe),
            holder,
            fence,
        ) || seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid_execution());
        }
        let mut next = self.clone();
        if !apply_revive_credential_replacement(
            &mut next.credential.current,
            &mut next.credential.key_generation,
            &mut next.credential.delivered,
            &mut next.credential.revoke_debt,
            authority,
            &at,
        ) {
            return Err(invalid_execution());
        }
        if !apply_revive_credential_schedule(
            &mut next.work.ready_at,
            &mut next.work.attempts,
            &mut next.work.lease,
            &mut next.updated_at,
            &mut next.revision,
            at,
        ) {
            return Err(invalid_execution());
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}
