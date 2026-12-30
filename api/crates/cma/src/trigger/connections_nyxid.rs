//! NyxID service-connection adapter for Trigger Launch requirements.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use layer2_core::trigger_domain::{
    BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
    ServiceConnectionMetadata, ServiceRequirement,
};
use layer2_core::{ServiceId, StoreError, SubjectId};
use reqwest::{Client, RequestBuilder, Response, Url};
use serde::Deserialize;
use tokio::time::{timeout_at, Instant};

use cma_auth::auth::{persistence::SecretValue, AuthState, ProviderRetryAfter};
use cma_trigger::nyxid::{
    protocol, response, unavailable, HandoffService, NyxidTransport, PROVIDER_UNAVAILABLE,
};

mod catalog;
mod composition;
mod github;
#[cfg(test)]
mod read_retry;

use protocol::{
    bounded_user_services, canonical_browser_origin, malformed, selected_catalog_service,
    valid_provider_id, UserServiceRow,
};
use response::decode;

#[allow(
    unused_imports,
    reason = "exported for the production Trigger composition introduced by #824"
)]
pub(crate) use composition::CmaServiceConnectionBroker;
pub(crate) use github::{
    GitHubConnections, GitHubRepositoryCheck, GitHubRepositoryNeed, GitHubScopeCheck,
    VerifiedGitHubConnection, GITHUB_SERVICE,
};

const CREDENTIAL_UNAVAILABLE: &str = "visitor credential lookup failed";
const PROVIDER_HTTP_TIMEOUT: Duration = Duration::from_secs(15);

fn provider_retry_delay(headers: &reqwest::header::HeaderMap) -> Duration {
    ProviderRetryAfter::from_headers(headers).remaining()
}

#[async_trait]
pub(crate) trait VisitorCredentialSource: Send + Sync {
    async fn credential_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, StoreError>;
}

#[async_trait]
impl VisitorCredentialSource for AuthState {
    async fn credential_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, StoreError> {
        self.delegated_credential_for(owner).await
    }
}

pub(crate) struct NyxidServiceConnectionBroker {
    http: Client,
    base_url: String,
    browser_origin: Url,
    callback_origin: Option<Url>,
    credentials: Arc<dyn VisitorCredentialSource>,
}

impl NyxidServiceConnectionBroker {
    #[allow(
        dead_code,
        reason = "callback-free constructor remains useful for isolated broker tests"
    )]
    pub(crate) fn new<T>(
        http: Client,
        base_url: impl Into<String>,
        browser_origin: impl AsRef<str>,
        credentials: Arc<T>,
    ) -> Result<Self, ServiceConnectionError>
    where
        T: VisitorCredentialSource + 'static,
    {
        Self::new_with_callback(http, base_url, browser_origin, None::<&str>, credentials)
    }

    pub(crate) fn new_with_callback<T>(
        http: Client,
        base_url: impl Into<String>,
        browser_origin: impl AsRef<str>,
        callback_origin: Option<impl AsRef<str>>,
        credentials: Arc<T>,
    ) -> Result<Self, ServiceConnectionError>
    where
        T: VisitorCredentialSource + 'static,
    {
        Ok(Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            browser_origin: canonical_browser_origin(browser_origin.as_ref())?,
            callback_origin: callback_origin
                .map(|origin| canonical_browser_origin(origin.as_ref()))
                .transpose()?,
            credentials,
        })
    }

    async fn credential(&self, owner: &SubjectId) -> Result<SecretValue, ServiceConnectionError> {
        self.credentials
            .credential_for(owner)
            .await
            .map_err(|_| unavailable(CREDENTIAL_UNAVAILABLE))?
            .ok_or(ServiceConnectionError::Refused)
    }

    fn transport(&self) -> NyxidTransport<'_> {
        NyxidTransport::new(&self.http, &self.base_url, provider_retry_delay)
    }

    async fn send(
        &self,
        request: RequestBuilder,
        missing_is_not_found: bool,
        deadline: Option<Instant>,
    ) -> Result<Response, ServiceConnectionError> {
        self.transport()
            .send(request, missing_is_not_found, deadline)
            .await
    }

    fn endpoint(&self, path: &str) -> String {
        self.transport().endpoint(path)
    }
}

#[async_trait]
impl ServiceConnectionBroker for NyxidServiceConnectionBroker {
    async fn describe_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        if services.is_empty() {
            return Ok(Vec::new());
        }
        let credential = self.credential(owner).await?;
        self.transport()
            .catalog_metadata(credential.expose(), &self.browser_origin, services)
            .await
    }

    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        if services.is_empty() {
            return Ok(Vec::new());
        }
        // Credential resolution may be settling an admitted token rotation.
        // Let it finish and charge that time against the original read budget.
        let deadline = Instant::now() + PROVIDER_HTTP_TIMEOUT;
        let credential = self.credential(owner).await?;
        self.transport()
            .requirements(credential.expose(), services, deadline)
            .await
    }

    async fn create_handoff(
        &self,
        owner: &SubjectId,
        service: &ServiceId,
        _intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        let service = HandoffService::new(service)?;
        let credential = self.credential(owner).await?;
        self.transport()
            .create_handoff(
                credential.expose(),
                service,
                &self.browser_origin,
                self.callback_origin.as_ref(),
            )
            .await
    }

    async fn handoff_state(
        &self,
        owner: &SubjectId,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        let credential = self.credential(owner).await?;
        self.transport()
            .handoff_state(credential.expose(), external_id, service)
            .await
    }
}
