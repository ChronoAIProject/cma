//! Model access and service integrations have separate connection authority.

use std::collections::BTreeSet;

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
    pub fn connection_services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        let provider = self.agent_provider.connection_services();
        let mut services = self
            .integration_connection_services()
            .into_iter()
            .filter(|service| grants.contains(service))
            .collect::<Vec<_>>();
        for service in grants
            .iter()
            .filter(|service| !provider.contains(service.as_str()))
        {
            if !services.contains(service) {
                services.push(service.clone());
            }
        }
        use super::rules::{model_connection, ModelConnection};
        let provider = match model_connection(
            self.model_access == ModelAccess::OwnCredentials,
            grants
                .iter()
                .any(|service| service.as_str() == provider.managed),
            grants
                .iter()
                .any(|service| service.as_str() == provider.legacy_managed),
        ) {
            ModelConnection::Subscription => provider.subscription,
            ModelConnection::Managed => provider.managed,
            ModelConnection::LegacyManaged => provider.legacy_managed,
        };
        services.push(ServiceId::new(provider));
        services
    }

    /// The common authority calculation for cold and warmed-up admission.
    /// Subscription access never grants the managed LLM service implicitly.
    pub fn credential_services(&self, baseline: &[ServiceId]) -> Vec<ServiceId> {
        let provider = self.agent_provider.connection_services();
        let mut services = self
            .service_scopes()
            .iter()
            .chain(baseline)
            .filter(|service| !provider.contains(service.as_str()))
            .cloned()
            .collect::<BTreeSet<_>>();
        if self.model_access == ModelAccess::ChronoaiManaged {
            services.insert(ServiceId::new(provider.managed));
        }
        services.into_iter().collect()
    }
}
