//! Model access and service integrations have separate connection authority.

use std::collections::BTreeSet;

use crate::ServiceId;

use super::{ModelAccess, SandboxProfileContent};

impl SandboxProfileContent {
    /// Existing published revisions may contain a model service in the old
    /// service picker. Interpret it without rewriting the immutable revision.
    pub fn integration_connection_services(&self) -> Vec<ServiceId> {
        let provider = self.agent_provider.connection_services();
        self.service_scopes()
            .iter()
            .filter(|service| !provider.contains(service.as_str()))
            .cloned()
            .collect()
    }

    /// A stable sequence lets the browser finish service integrations first,
    /// then connect the selected model provider before resource assignment.
    pub fn connection_services(&self) -> Vec<ServiceId> {
        let provider = self.agent_provider.connection_services();
        let mut services = self.integration_connection_services();
        services.push(ServiceId::new(match self.model_access {
            ModelAccess::ChronoaiManaged => provider.managed,
            ModelAccess::OwnCredentials => provider.subscription,
        }));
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
        use crate::rules::{model_connection, ModelConnection};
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
    // formal: blocked — Collect credential grants in sorted order without duplicates. | BTreeSet | profiles::service_selection::credential_service checks each candidate from the original profile, baseline and provider. cma-sandbox-contract proves AgentProvider::connection_services for the three provider IDs. BTreeSet orders and deduplicates the grants. | service_selection::credential_grants_match_the_profile_and_baseline
    pub fn credential_services(&self, baseline: &[ServiceId]) -> Vec<ServiceId> {
        use super::service_selection::{credential_service, ServiceSource};
        let provider = self.agent_provider.connection_services();
        let managed = ServiceId::new(provider.managed);
        let selected = self
            .service_scopes()
            .iter()
            .map(|id| (ServiceSource::Selected, id));
        let baseline = baseline.iter().map(|id| (ServiceSource::Baseline, id));
        let candidates = selected
            .chain(baseline)
            .chain([(ServiceSource::Provider, &managed)]);
        let mut services = BTreeSet::new();
        for (source, service) in candidates {
            if credential_service(
                service.as_str(),
                source,
                self.model_access == ModelAccess::ChronoaiManaged,
                provider.managed,
                provider.legacy_managed,
                provider.subscription,
            ) {
                services.insert(service.clone());
            }
        }
        services.into_iter().collect()
    }
}
