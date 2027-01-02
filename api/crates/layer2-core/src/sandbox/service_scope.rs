//! Exact owner scope revisions retain runtime, home and conversation identity.
use cma_sandbox_domain::sandbox_service_rosters::scope::{
    scope_service_names, validate_revised_service_scope, ScopeConnection, ServiceScopeParent,
    StoredServiceScope,
};

use crate::{seconds_from_rfc3339, ServiceId, SubjectId};

use super::credential::ServiceConnectionSelection;
use super::{Sandbox, SandboxModelError, SandboxServiceScopeRevision, SandboxStatus};

impl Sandbox {
    // formal: blocked — Validate the actual optional owner revision and its exact runtime and service rosters. | cross-crate call | Domain validates all original scope, connection, runtime and floor fields in order. | sandbox::service_scope_tests::stored_scope_keeps_original_connection_runtime_and_historical_roster
    pub(super) fn validate_service_scope(&self) -> Result<(), SandboxModelError> {
        validate_revised_service_scope(
            ServiceScopeParent {
                managed: self.credential.source.is_managed(),
                owner: self.owner.as_str(),
                created: &self.created_at,
                updated: &self.updated_at,
                reserved: self.credential.key_generation,
                last_grant: self
                    .credential
                    .service_grants
                    .last()
                    .map(|grant| grant.credential_generation_floor),
            },
            self.credential
                .service_scope
                .as_ref()
                .map(|scope| StoredServiceScope {
                    revision: scope.revision,
                    services: &scope.services,
                    connection: scope.connection.as_ref().map(|connection| ScopeConnection {
                        service: connection.service.as_str(),
                        identifier: connection.connection_id.as_bytes(),
                    }),
                    author: scope.authorized_by.as_str(),
                    authorized_at: &scope.authorized_at,
                    floor: scope.credential_generation_floor,
                    runtime: &scope.runtime,
                    bound_at: &scope.runtime.bound_at,
                    runtime_services: &scope.runtime_services,
                }),
        )
    }

    /// Admit the exact owner-authorized scope and a new credential delivery.
    /// The owner service validates its mandatory baseline before this operation.
    pub fn revise_live_service_access(
        &mut self,
        owner: &SubjectId,
        services: &[ServiceId],
        at: String,
    ) -> Result<SandboxServiceScopeRevision, SandboxModelError> {
        self.revise_live_service_access_with_connection(owner, services, None, at)
    }

    /// Adopt an explicit connection choice in the same revision that fences its
    /// credential issuance. A later scope edit preserves a retained choice
    /// until the owner changes it or removes that service.
    pub fn revise_live_service_access_with_connection(
        &mut self,
        owner: &SubjectId,
        services: &[ServiceId],
        connection: Option<ServiceConnectionSelection>,
        at: String,
    ) -> Result<SandboxServiceScopeRevision, SandboxModelError> {
        self.validate()?;
        if owner != &self.owner
            || !self.credential.source.is_managed()
            || !valid_services(services)
            || connection
                .as_ref()
                .is_some_and(|selection| !selection.matches_scope(services))
            || self.status != SandboxStatus::Active
            || self.runtime.as_ref().is_none_or(|runtime| {
                runtime
                    .provision_generation
                    .is_none_or(|generation| generation == 0)
            })
            || self.lifecycle.background_checkpoint.is_some()
            || self.lifecycle.checkpoint_capture.is_some()
            || !self.credential.delivered
            || self.credential.current.is_none()
            || self.needs_service_access_credential()
            || self.credential.pending.is_some()
            || !self.credential.revoke_debt.is_empty()
            || seconds_from_rfc3339(&at)
                .zip(seconds_from_rfc3339(&self.updated_at))
                .is_none_or(|(at, updated)| at < updated)
        {
            return Err(invalid());
        }
        let mut services = services.to_vec();
        services.sort();
        if services.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(invalid());
        }
        let connection = connection.or_else(|| {
            self.credential
                .selected_connection()
                .filter(|selection| selection.matches_scope(&services))
                .cloned()
        });
        let runtime = self.runtime.as_ref().ok_or_else(invalid)?;
        let scope = SandboxServiceScopeRevision {
            revision: self
                .credential
                .service_scope
                .as_ref()
                .map_or(0, |scope| scope.revision)
                .checked_add(1)
                .ok_or_else(invalid)?,
            services,
            connection,
            authorized_by: owner.clone(),
            authorized_at: at.clone(),
            // Skip a generation any expired pre-revision worker may mint.
            credential_generation_floor: self.credential.next_generation().ok_or_else(invalid)?,
            runtime: runtime.clone(),
            runtime_services: self.credential.runtime_reaches(runtime),
        };
        let mut next = self.clone();
        next.credential.key_generation = scope.credential_generation_floor;
        next.credential.next_generation().ok_or_else(invalid)?;
        // Maintenance discovers the scope from its generation floor after commit.
        next.credential.service_scope = Some(scope.clone());
        next.revision = next.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(scope)
    }
}

// formal: blocked — Validate the exact original owner service identifiers and bounded roster. | cross-crate call | Domain scope_service_names applies the existing grammar to all actual typed names. | sandbox::service_scope_tests::stored_scope_keeps_original_connection_runtime_and_historical_roster
fn valid_services(services: &[ServiceId]) -> bool {
    scope_service_names(services)
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.service_scope")
}
