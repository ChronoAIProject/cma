use std::sync::Arc;

use layer2_core::profiles::authoring::AuthoringCredential;
use layer2_core::sandbox::{
    agent_access::AgentAccessError,
    agent_access_catalog::{RequestableCatalog, RequestableCatalogSource},
};

use layer2_core::trigger_domain::{
    BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
    ServiceConnectionMetadata, ServiceRequirement, ServiceRequirementState,
};
use layer2_core::{ServiceId, SubjectId};

use super::{NyxidServiceConnectionBroker, VerifiedGitHubConnection, PROVIDER_HTTP_TIMEOUT};
use cma_auth::auth::{AuthMode, AuthState};
use cma_connections::{CodexSubscriptions, SubscriptionError};
use cma_trigger::connection_routing::{HostedSubscriptionConnection, RoutedServiceConnections};
use cma_trigger::subscription_rules::{
    hosted_subscription_handoff_failure, hosted_subscription_requirement,
    HostedSubscriptionFailure, HostedSubscriptionHandoff, HostedSubscriptionRequirement,
};
use layer3_adapter::codex::CODEX_SUBSCRIPTION_CONNECTION;

const INVALID_PROVIDER_CONFIGURATION: &str =
    "NyxID service connection configuration was not usable";

/// The service-connection boundary available in every supported auth mode.
pub(crate) struct CmaServiceConnectionBroker {
    mode: BrokerMode,
    subscriptions: Option<Arc<CodexSubscriptions>>,
}

enum BrokerMode {
    Provider(Box<NyxidServiceConnectionBroker>),
    Trusted,
}

#[async_trait::async_trait]
impl RequestableCatalogSource for CmaServiceConnectionBroker {
    async fn requestable_catalog(
        &self,
        owner: &SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, AgentAccessError> {
        let BrokerMode::Provider(broker) = &self.mode else {
            return Err(AgentAccessError::Unavailable);
        };
        broker
            .read_requestable_catalog(owner, credential)
            .await
            .map_err(|error| {
                let kind = match error {
                    ServiceConnectionError::NotFound => "not_found",
                    ServiceConnectionError::Refused => "refused",
                    ServiceConnectionError::Unavailable(_) => "unavailable",
                    ServiceConnectionError::Malformed(_) => "malformed",
                };
                tracing::warn!(kind, "Requestable service catalog read failed");
                AgentAccessError::Unavailable
            })
    }
}

impl CmaServiceConnectionBroker {
    #[cfg(test)]
    pub(in crate::trigger) fn with_fixture_provider(broker: NyxidServiceConnectionBroker) -> Self {
        Self {
            mode: BrokerMode::Provider(Box::new(broker)),
            subscriptions: None,
        }
    }

    pub(crate) async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> Option<super::GitHubConnections> {
        match &self.mode {
            BrokerMode::Provider(broker) => {
                Some(broker.github_connections(owner, observe_accounts).await)
            }
            BrokerMode::Trusted => None,
        }
    }

    pub(crate) async fn verify_github_repository(
        &self,
        owner: &SubjectId,
        repository: &layer1_public::rest::AgentLifecycleRepository,
        retained_connection: Option<&str>,
        pinned_commit: Option<&str>,
    ) -> super::GitHubRepositoryCheck {
        match &self.mode {
            BrokerMode::Provider(broker) => {
                broker
                    .verify_github_repository(owner, repository, retained_connection, pinned_commit)
                    .await
            }
            BrokerMode::Trusted => super::GitHubRepositoryCheck::Scope(
                super::GitHubScopeCheck::VerificationUnavailable,
            ),
        }
    }

    pub(crate) async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: super::GitHubRepositoryNeed,
    ) -> super::GitHubScopeCheck {
        match &self.mode {
            BrokerMode::Provider(broker) => {
                broker
                    .exact_github_scope_check(owner, connection_id, need)
                    .await
            }
            BrokerMode::Trusted => super::GitHubScopeCheck::VerificationUnavailable,
        }
    }

    pub(crate) async fn verify_github_repo_token(
        &self,
        credential: &cma_auth::auth::persistence::SecretValue,
        connection_id: &str,
    ) -> Result<VerifiedGitHubConnection, ServiceConnectionError> {
        match &self.mode {
            BrokerMode::Provider(broker) => {
                broker
                    .verify_github_repo_token(
                        credential,
                        connection_id,
                        tokio::time::Instant::now() + PROVIDER_HTTP_TIMEOUT,
                    )
                    .await
            }
            BrokerMode::Trusted => Err(ServiceConnectionError::Refused),
        }
    }

    pub(crate) async fn verify_github_token_for(
        &self,
        credential: &cma_auth::auth::persistence::SecretValue,
        connection_id: &str,
        need: super::GitHubRepositoryNeed,
    ) -> Result<VerifiedGitHubConnection, ServiceConnectionError> {
        match &self.mode {
            BrokerMode::Provider(broker) => {
                broker
                    .verify_github_token_for(
                        credential,
                        connection_id,
                        Some(need),
                        tokio::time::Instant::now() + PROVIDER_HTTP_TIMEOUT,
                    )
                    .await
            }
            BrokerMode::Trusted => Err(ServiceConnectionError::Refused),
        }
    }

    /// Build the broker from the same auth configuration used by request auth.
    #[allow(
        dead_code,
        reason = "callback-free constructor remains useful for isolated broker tests"
    )]
    pub(crate) fn from_auth_config(
        auth_mode: &AuthMode,
        nyxid_public_url: Option<&str>,
        auth: Arc<AuthState>,
    ) -> Result<Self, ServiceConnectionError> {
        Self::from_auth_config_with_callback(auth_mode, nyxid_public_url, None, auth)
    }

    pub(crate) fn from_auth_config_with_callback(
        auth_mode: &AuthMode,
        nyxid_public_url: Option<&str>,
        cma_public_url: Option<&str>,
        auth: Arc<AuthState>,
    ) -> Result<Self, ServiceConnectionError> {
        match auth_mode {
            AuthMode::Provider { base_url, .. } => {
                let browser_origin = nyxid_public_url.ok_or_else(invalid_provider_configuration)?;
                let http = cma_kit_http::outgoing::no_redirect_client()
                    .timeout(PROVIDER_HTTP_TIMEOUT)
                    .build()
                    .expect("the rustls HTTP client builds");
                NyxidServiceConnectionBroker::new_with_callback(
                    http,
                    base_url,
                    browser_origin,
                    cma_public_url,
                    auth,
                )
                .map(|broker| Self {
                    mode: BrokerMode::Provider(Box::new(broker)),
                    subscriptions: None,
                })
            }
            AuthMode::Trusted { .. } => Ok(Self {
                mode: BrokerMode::Trusted,
                subscriptions: None,
            }),
        }
    }

    pub(crate) fn with_subscriptions(mut self, subscriptions: Arc<CodexSubscriptions>) -> Self {
        self.subscriptions = Some(subscriptions);
        self
    }

    fn routed_connections(&self) -> RoutedServiceConnections<'_> {
        RoutedServiceConnections {
            provider: match &self.mode {
                BrokerMode::Provider(broker) => Some(broker.as_ref()),
                BrokerMode::Trusted => None,
            },
            subscription: self,
            subscription_id: CODEX_SUBSCRIPTION_CONNECTION,
        }
    }

    fn subscriptions(&self) -> Result<&Arc<CodexSubscriptions>, ServiceConnectionError> {
        self.subscriptions
            .as_ref()
            .ok_or(ServiceConnectionError::Refused)
    }
}

#[async_trait::async_trait]
impl ServiceConnectionBroker for CmaServiceConnectionBroker {
    async fn describe_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        self.routed_connections()
            .describe_services(owner, services)
            .await
    }

    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        self.routed_connections()
            .requirements(owner, services)
            .await
    }

    async fn create_handoff(
        &self,
        owner: &SubjectId,
        service: &ServiceId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        self.routed_connections()
            .create_handoff(owner, service, intent_id)
            .await
    }

    async fn handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        self.routed_connections()
            .handoff_state(owner, external_id, service)
            .await
    }
}

#[async_trait::async_trait]
impl HostedSubscriptionConnection for CmaServiceConnectionBroker {
    async fn subscription_requirement(
        &self,
        owner: &SubjectId,
    ) -> Result<ServiceRequirementState, ServiceConnectionError> {
        let failure = self
            .subscriptions()?
            .tokens(owner, false, None)
            .await
            .err()
            .map(subscription_failure);
        Ok(match hosted_subscription_requirement(failure) {
            HostedSubscriptionRequirement::Satisfied => ServiceRequirementState::Satisfied,
            HostedSubscriptionRequirement::Missing => ServiceRequirementState::Missing,
            HostedSubscriptionRequirement::Inactive => ServiceRequirementState::Inactive,
            HostedSubscriptionRequirement::Unknown => ServiceRequirementState::Unknown,
        })
    }

    async fn create_subscription_handoff(
        &self,
        owner: &SubjectId,
        intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        let login = self
            .subscriptions()?
            .start(owner, intent_id)
            .await
            .map_err(|error| {
                let refusal =
                    hosted_subscription_handoff_failure(subscription_failure(error), false);
                subscription_error(error, refusal)
            })?;
        Ok(BrokerHandoff {
            external_id: login.intent,
            hosted_url: login.device.verification_url,
            expires_at: layer2_core::rfc3339_at(login.expires_at),
        })
    }

    async fn subscription_handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        match self.subscriptions()?.status(owner, external_id).await {
            Ok(login) => Ok(login.state),
            Err(error) => {
                let refusal =
                    hosted_subscription_handoff_failure(subscription_failure(error), true);
                match refusal {
                    HostedSubscriptionHandoff::Cancelled => Ok(BrokerHandoffState::Cancelled),
                    _ => Err(subscription_error(error, refusal)),
                }
            }
        }
    }
}

fn subscription_failure(error: SubscriptionError) -> HostedSubscriptionFailure {
    match error {
        SubscriptionError::SignInRequired => HostedSubscriptionFailure::SignInRequired,
        SubscriptionError::InvalidAccount | SubscriptionError::Expired => {
            HostedSubscriptionFailure::InactiveAccount
        }
        SubscriptionError::Changed => HostedSubscriptionFailure::Changed,
        SubscriptionError::Unavailable => HostedSubscriptionFailure::Unavailable,
        SubscriptionError::Cancelled => HostedSubscriptionFailure::Other,
    }
}

fn subscription_error(
    error: SubscriptionError,
    refusal: HostedSubscriptionHandoff,
) -> ServiceConnectionError {
    match refusal {
        HostedSubscriptionHandoff::Unavailable => {
            ServiceConnectionError::Unavailable(error.to_string())
        }
        HostedSubscriptionHandoff::Cancelled | HostedSubscriptionHandoff::Refused => {
            ServiceConnectionError::Refused
        }
    }
}

fn invalid_provider_configuration() -> ServiceConnectionError {
    ServiceConnectionError::Malformed(INVALID_PROVIDER_CONFIGURATION.to_owned())
}

#[cfg(test)]
#[path = "composition_tests.rs"]
mod tests;

#[async_trait::async_trait]
impl cma_connections::github::RepositoryAccess for CmaServiceConnectionBroker {
    async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> Option<Box<dyn cma_connections::github::RepositoryInventory>> {
        self.github_connections(owner, observe_accounts)
            .await
            .map(|inventory| {
                Box::new(inventory) as Box<dyn cma_connections::github::RepositoryInventory>
            })
    }

    async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: super::GitHubRepositoryNeed,
    ) -> Box<dyn cma_connections::github::RepositoryScopeEvidence> {
        Box::new(
            self.exact_github_scope_check(owner, connection_id, need)
                .await,
        )
    }
}
