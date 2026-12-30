//! Trigger routing across the external provider and hosted subscription.

use async_trait::async_trait;
use layer2_core::trigger_domain::{
    BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
    ServiceConnectionMetadata, ServiceConnectionMode, ServiceRequirement, ServiceRequirementState,
};
use layer2_core::{ServiceId, SubjectId};

use crate::connection_routing_rules::{
    connection_request_position, connection_requirements_allowed, is_subscription_connection,
};

/// Owner-scoped effects of the hosted subscription service.
#[async_trait]
pub trait HostedSubscriptionConnection: Send + Sync {
    async fn subscription_requirement(
        &self,
        owner: &SubjectId,
    ) -> Result<ServiceRequirementState, ServiceConnectionError>;

    async fn create_subscription_handoff(
        &self,
        owner: &SubjectId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError>;

    async fn subscription_handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
    ) -> Result<BrokerHandoffState, ServiceConnectionError>;
}

/// Routes connection requests using the configured ports for this serving mode.
pub struct RoutedServiceConnections<'a> {
    pub provider: Option<&'a dyn ServiceConnectionBroker>,
    pub subscription: &'a dyn HostedSubscriptionConnection,
    pub subscription_id: &'a str,
}

impl RoutedServiceConnections<'_> {
    // formal: core — project the retained ServiceId into the exact routing rule.
    fn is_subscription(&self, service: &ServiceId) -> bool {
        is_subscription_connection(service.as_str(), self.subscription_id)
    }

    // formal: core — preserve the request order when collecting integration IDs.
    fn integration_ids(&self, services: &[ServiceId]) -> Vec<ServiceId> {
        services
            .iter()
            .filter(|service| !self.is_subscription(service))
            .cloned()
            .collect()
    }
}

#[async_trait]
impl ServiceConnectionBroker for RoutedServiceConnections<'_> {
    // formal: blocked — async_trait provider call and Vec projection. The exact
    // subscription route is proved by is_subscription_connection.
    async fn describe_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        let integrations = self.integration_ids(services);
        let mut metadata = match self.provider {
            Some(provider) => provider.describe_services(owner, &integrations).await?,
            None => Vec::new(),
        };
        if services.iter().any(|service| self.is_subscription(service)) {
            metadata.push(ServiceConnectionMetadata {
                service: ServiceId::new(self.subscription_id),
                display_name: Some("My Codex subscription".into()),
                connection_mode: ServiceConnectionMode::Hosted,
                setup_url: None,
            });
        }
        Ok(metadata)
    }

    // formal: blocked — async_trait provider and subscription calls and Vec
    // sorting. Plain-data admission and position decisions use the proved rules.
    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        let integrations = self.integration_ids(services);
        if !connection_requirements_allowed(self.provider.is_some(), integrations.len()) {
            return Err(ServiceConnectionError::Refused);
        }
        let mut requirements = match self.provider {
            Some(provider) => provider.requirements(owner, &integrations).await?,
            None => Vec::new(),
        };
        if services.iter().any(|service| self.is_subscription(service)) {
            requirements.push(ServiceRequirement {
                service: ServiceId::new(self.subscription_id),
                state: self.subscription.subscription_requirement(owner).await?,
            });
        }
        let requested: Vec<_> = services.iter().map(ServiceId::as_str).collect();
        requirements.sort_by_key(|requirement| {
            connection_request_position(requirement.service.as_str(), &requested)
        });
        Ok(requirements)
    }

    // formal: blocked — async_trait handoff calls use the proved exact ID route.
    async fn create_handoff(
        &self,
        owner: &SubjectId,
        service: &ServiceId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        if self.is_subscription(service) {
            return self
                .subscription
                .create_subscription_handoff(owner, intent_id)
                .await;
        }
        let provider = self.provider.ok_or(ServiceConnectionError::Refused)?;
        provider.create_handoff(owner, service, intent_id).await
    }

    // formal: blocked — async_trait state reads use the proved exact ID route.
    async fn handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        if self.is_subscription(service) {
            return self
                .subscription
                .subscription_handoff_state(owner, external_id)
                .await;
        }
        let provider = self.provider.ok_or(ServiceConnectionError::Refused)?;
        provider.handoff_state(owner, external_id, service).await
    }
}
