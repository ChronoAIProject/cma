//! Model access and service integrations have separate connection authority.

use cma_types::ServiceId;

use super::sandbox::{ModelAccess, SandboxProfileContent};

impl SandboxProfileContent {
    /// Existing published revisions may contain a model service in the old
    /// service picker. Interpret it without rewriting the immutable revision.
    // formal: core — Select the actual service scopes in their original order, then copy the chosen IDs. | profiles::connection_rules::integration_service_names
    pub fn integration_connection_services(&self) -> Vec<ServiceId> {
        super::connection_rules::integration_service_names(
            self.service_scopes(),
            self.agent_provider.connection_services(),
        )
        .into_iter()
        .cloned()
        .collect()
    }

    /// A stable sequence lets the browser finish service integrations first,
    /// then connect the selected model provider before resource assignment.
    // formal: core — Append the requirement selected by the actual model access and provider. | profiles::connection_rules::append_profile_model_requirement
    pub fn connection_services(&self) -> Vec<ServiceId> {
        let mut services = self.integration_connection_services();
        super::connection_rules::append_profile_model_requirement(
            &mut services,
            self.model_access,
            self.agent_provider.connection_services(),
        );
        services
    }

    /// Existing sandboxes retain their admitted grants, including explicit
    /// integration additions and the legacy managed route until migrated.
    // formal: core — Select and extend the actual granted scopes, then append the checked model route. | profiles::connection_rules::profile_grant_integrations
    pub fn connection_services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        let provider = self.agent_provider.connection_services();
        let mut services = super::connection_rules::profile_grant_integrations(
            self.service_scopes(),
            grants,
            provider,
        );
        super::connection_rules::append_profile_grant_model_requirement(
            &mut services,
            self.model_access,
            provider,
            grants,
        );
        services
    }

    /// The common authority calculation for cold and warmed-up admission.
    /// Subscription access never grants the managed LLM service implicitly.
    // formal: core — Filter the original scopes and baseline, then use the checked sorted union. | profiles::connection_rules::profile_credential_candidates
    pub fn credential_services(&self, baseline: &[ServiceId]) -> Vec<ServiceId> {
        use crate::credential::service_reaches::{canonical_service_names, own_service_ids};

        let names = super::connection_rules::profile_credential_candidates(
            self.service_scopes(),
            baseline,
            self.model_access,
            self.agent_provider.connection_services(),
        );
        own_service_ids(&canonical_service_names(names))
    }
}
