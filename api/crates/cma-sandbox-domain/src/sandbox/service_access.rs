use crate::sandbox::ProviderRequest;
use std::collections::BTreeSet;

use cma_types::{seconds_from_rfc3339, ServiceId, SubjectId};

use super::{Sandbox, SandboxEventKind, SandboxModelError, SandboxServiceGrant};

mod rules;
pub use crate::access_services::{scope_service_ids_valid, scope_service_name_valid};
pub use rules::{
    additive_service_name_valid, cold_service_access_settled, service_access_request_time_valid,
    service_access_rotation_required, stored_service_grant_header_valid, StoredServiceGrantHeader,
    live_delivery_authority_matches, live_service_delivery_runtime_matches,
    revive_credential_generation_allowed, revive_service_access_authority_matches,
    route_live_service_delivery, route_scoped_live_service_delivery, LiveServiceDelivery,
};

const MAX_ADDITIONAL_SERVICES: usize = 32;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn validate_service_access(&self) -> Result<(), SandboxModelError> {
        self.validate_service_scope()?;
        if self.credential.service_grants.is_empty() {
            return Ok(());
        }
        let created = seconds_from_rfc3339(&self.created_at).ok_or_else(invalid_access)?;
        let updated = seconds_from_rfc3339(&self.updated_at).ok_or_else(invalid_access)?;
        let mut seen = self
            .credential
            .reaches
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut previous = created;
        let mut count = 0;
        let mut generation_floor = 0;
        for grant in &self.credential.service_grants {
            let at = seconds_from_rfc3339(&grant.authorized_at).ok_or_else(invalid_access)?;
            if !stored_service_grant_header_valid(StoredServiceGrantHeader {
                owner: self.owner.as_str(),
                author: grant.authorized_by.as_str(),
                previous_time: previous,
                issued_time: at,
                updated_time: updated,
                previous_floor: generation_floor,
                floor: grant.credential_generation_floor,
                reserved: self.credential.key_generation,
            }) || grant.services.is_empty()
                || !grant.services.windows(2).all(|pair| pair[0] < pair[1])
                || grant
                    .services
                    .iter()
                    .any(|service| !valid_service(service) || !seen.insert(service.clone()))
            {
                return Err(invalid_access());
            }
            previous = at;
            generation_floor = grant.credential_generation_floor;
            count += grant.services.len();
            if count > MAX_ADDITIONAL_SERVICES {
                return Err(invalid_access());
            }
        }
        Ok(())
    }

    /// Admission changes authority only between runtimes, never during owner work.
    pub fn grant_service_access(
        &mut self,
        owner: &SubjectId,
        services: &[ServiceId],
        at: String,
    ) -> Result<Option<SandboxServiceGrant>, SandboxModelError> {
        self.validate()?;
        if !self.credential.source.is_managed()
            || owner != &self.owner
            || services.is_empty()
            || services.len() > MAX_ADDITIONAL_SERVICES
            || services.iter().any(|service| !valid_service(service))
            || !service_access_request_time_valid(
                seconds_from_rfc3339(&at),
                seconds_from_rfc3339(&self.updated_at),
            )
        {
            return Err(invalid_access());
        }
        let effective = self
            .credential
            .effective_reaches()
            .into_iter()
            .collect::<BTreeSet<_>>();
        let additions = services
            .iter()
            .filter(|service| !effective.contains(*service))
            .cloned()
            .collect::<BTreeSet<_>>();
        if additions.is_empty() {
            return Ok(None);
        }
        if !self.service_access_is_settled() || self.credential.service_scope.is_some() {
            return Err(invalid_access());
        }
        let grant = SandboxServiceGrant {
            services: additions.into_iter().collect(),
            authorized_by: owner.clone(),
            authorized_at: at.clone(),
            credential_generation_floor: self
                .credential
                .next_generation()
                .ok_or_else(invalid_access)?,
        };
        let mut next = self.clone();
        next.credential.service_grants.push(grant.clone());
        // Skip material an expired pre-grant worker might still mint in custody.
        next.credential.key_generation = grant.credential_generation_floor;
        next.updated_at = at;
        next.revision = next.revision.checked_add(1).ok_or_else(invalid_access)?;
        next.validate()?;
        *self = next;
        Ok(Some(grant))
    }

    // formal: core — Pass the original credential states and return the existing typed access refusal. | credential::service_access_successor_allowed
    pub fn validate_service_access_successor(&self, next: &Self) -> Result<(), SandboxModelError> {
        if crate::credential::service_access_successor_allowed(&self.credential, &next.credential) {
            Ok(())
        } else {
            Err(invalid_access())
        }
    }

    // formal: core — Pass status and presence of the three original barriers. | sandbox::service_access::rules::cold_service_access_settled
    pub fn service_access_is_settled(&self) -> bool {
        cold_service_access_settled(
            self.status,
            self.runtime.is_some(),
            self.lifecycle.checkpoint_capture.is_some(),
            self.credential.pending.is_some(),
        )
    }

    pub fn validate_service_access_transaction(
        &self,
        next: &Self,
        event: &SandboxEventKind,
        at: &str,
    ) -> Result<(), SandboxModelError> {
        if let SandboxEventKind::ServiceAccessRevised { scope } = event {
            let mut expected = self.clone();
            let actual = expected.revise_live_service_access_with_connection(
                &scope.authorized_by,
                &scope.services,
                scope.connection.clone(),
                at.into(),
            )?;
            return if &actual == scope.as_ref() && &expected == next {
                Ok(())
            } else {
                Err(invalid_access())
            };
        }
        let SandboxEventKind::ServiceAccessGranted { grant } = event else {
            return self.validate_service_access_successor(next);
        };
        let mut expected = self.clone();
        let actual =
            expected.grant_service_access(&grant.authorized_by, &grant.services, at.into())?;
        if actual.as_ref() != Some(grant) || &expected != next {
            return Err(invalid_access());
        }
        Ok(())
    }
}

// formal: core — Validate the exact bytes of the supplied ServiceId. | sandbox::service_access::rules::additive_service_name_valid
fn valid_service(service: &ServiceId) -> bool {
    additive_service_name_valid(service.as_str())
}

// formal: no decision — Construct the fixed field error.
fn invalid_access() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.service_access")
}
