//! Exact owner scope revisions retain runtime, home and conversation identity.

use crate::sandbox::ProviderRequest;
use cma_types::{seconds_from_rfc3339, ServiceId, SubjectId};

use super::lifecycle_execution_support::valid_runtime_binding;
use super::{Sandbox, SandboxModelError, SandboxServiceScopeRevision};
use crate::credential_records::ServiceConnectionSelection;

pub mod rules;
use rules::{scope_plan, service_scope_valid, ScopeHolder, ScopeRequest};

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: core — Pass the stored scope with the owner, the times and the generations of the Sandbox. | sandbox::service_scope::rules::service_scope_valid
    pub fn validate_service_scope(&self) -> Result<(), SandboxModelError> {
        let scope = self.credential.service_scope.as_ref();
        let holder = ScopeHolder {
            managed: self.credential.source.is_managed(),
            owner: self.owner.as_str(),
            runtime_valid: scope.is_some_and(|scope| {
                valid_runtime_binding(&scope.runtime, &scope.runtime.bound_at)
            }),
            bound_at: scope.and_then(|scope| seconds_from_rfc3339(&scope.runtime.bound_at)),
            authorized_at: scope.and_then(|scope| seconds_from_rfc3339(&scope.authorized_at)),
            created_at: seconds_from_rfc3339(&self.created_at),
            updated_at: seconds_from_rfc3339(&self.updated_at),
            key_generation: self.credential.key_generation,
            last_grant_floor: self
                .credential
                .service_grants
                .last()
                .map(|grant| grant.credential_generation_floor),
        };
        service_scope_valid(scope, holder)
            .then_some(())
            .ok_or_else(invalid)
    }

    /// Admit the exact owner-authorized scope and a new credential delivery.
    /// The owner service validates its mandatory baseline before this operation.
    // formal: no decision — Pass on the request without a chosen connection.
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
    // formal: core — Pass the request and the state of the Sandbox, then store the planned scope in a checked copy. | sandbox::service_scope::rules::scope_plan
    pub fn revise_live_service_access_with_connection(
        &mut self,
        owner: &SubjectId,
        services: &[ServiceId],
        connection: Option<ServiceConnectionSelection>,
        at: String,
    ) -> Result<SandboxServiceScopeRevision, SandboxModelError> {
        self.validate()?;
        let credential = &self.credential;
        let plan = scope_plan(&ScopeRequest {
            caller: owner.as_str(),
            owner: self.owner.as_str(),
            managed: credential.source.is_managed(),
            status: self.status,
            services,
            requested_connection: connection.as_ref(),
            retained_connection: credential.selected_connection(),
            runtime_generation: self
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation),
            background_checkpoint: self.lifecycle.background_checkpoint.is_some(),
            checkpoint_capture: self.lifecycle.checkpoint_capture.is_some(),
            credential_delivered: credential.delivered,
            credential_current: credential.current.is_some(),
            credential_outdated: self.needs_service_access_credential(),
            credential_pending: credential.pending.is_some(),
            revocations_open: !credential.revoke_debt.is_empty(),
            requested_at: seconds_from_rfc3339(&at),
            updated_at: seconds_from_rfc3339(&self.updated_at),
            scope_revision: credential
                .service_scope
                .as_ref()
                .map(|scope| scope.revision),
            key_generation: credential.key_generation,
            sandbox_revision: self.revision,
        })
        .ok_or_else(invalid)?;
        let runtime = self.runtime.as_ref().ok_or_else(invalid)?;
        let scope = SandboxServiceScopeRevision {
            revision: plan.scope_revision,
            services: plan.services,
            connection: plan.connection.cloned(),
            authorized_by: owner.clone(),
            authorized_at: at.clone(),
            // Skip a generation any expired pre-revision worker may mint.
            credential_generation_floor: plan.credential_generation_floor,
            runtime: runtime.clone(),
            runtime_services: credential.runtime_reaches(runtime),
        };
        let mut next = self.clone();
        next.credential.key_generation = scope.credential_generation_floor;
        // Maintenance discovers the scope from its generation floor after commit.
        next.credential.service_scope = Some(scope.clone());
        next.revision = plan.sandbox_revision;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(scope)
    }
}

// formal: no decision — Construct the fixed field error.
fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.service_scope")
}
