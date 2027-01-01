//! Compose serving relay identity, resource authorization and response writing.

use super::{ingress, relay_diagnostics::RelayDiagnostic, Refusal, Relay};
use axum::{
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use cma_conversation_service::{
    relay_public_access::{self as service, RelayPublicAccess},
    relay_public_access_policy::{
        relay_browser_match_order, relay_public_entry, RelayPublicEntryRefusal,
    },
};
use layer2_core::{
    resource_access::{CallerContext, ResourceAccessService},
    sandbox::{
        agent_attachments::AgentAttachmentService,
        agent_filesystem::{AgentFileService, FileWriteTarget},
        AgentReadService,
    },
    AgentId,
};
use std::sync::Arc;

#[cfg(test)]
use layer2_core::resource_access::ResourceTarget;
#[cfg(test)]
use std::time::SystemTime;

pub(super) use cma_conversation_service::relay_public_access::PublicRefusal;

pub(super) fn authorize_public<'a>(
    relay: &'a Relay,
    id: &'a AgentId,
    request: &'a Request,
    diagnostic: Option<&'a RelayDiagnostic>,
    browser_proof: Option<&'a crate::auth::relay::BrowserRelayProof>,
    capture_write_target: bool,
) -> impl std::future::Future<
    Output = Result<Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>, Response>,
> + use<'a> {
    let access = relay.public_access.get();
    let context = request
        .extensions()
        .get::<layer2_core::resource_access::CallerContext>();
    let credential = request
        .extensions()
        .get::<layer1_public::DelegatedCredential>()
        .map(layer1_public::DelegatedCredential::value);
    let input = context.map(|context| PublicRequest {
        id,
        method: request.method(),
        uri: request.uri(),
        headers: ingress::headers(request),
        context,
        credential,
        browser_proof,
        peer_browser: request
            .extensions()
            .get::<crate::auth::relay::PeerBrowserReceipt>(),
        capture_write_target,
    });
    async move {
        let (access, input) =
            relay_public_entry(access, input).map_err(|refusal| match refusal {
                RelayPublicEntryRefusal::Unavailable => {
                    super::http::unavailable_with(diagnostic, Refusal::AuthorizationUnavailable)
                }
                RelayPublicEntryRefusal::MissingRequester => {
                    StatusCode::UNAUTHORIZED.into_response()
                }
            })?;
        access.authorize(input).await.map_err(|error| {
            if let (Some(diagnostic), PublicRefusal::Status(StatusCode::SERVICE_UNAVAILABLE)) =
                (diagnostic, &error)
            {
                diagnostic.record_authorization_unavailable();
            }
            refusal(error)
        })
    }
}

pub(super) struct PublicRequest<'a> {
    pub id: &'a AgentId,
    pub method: &'a Method,
    pub uri: &'a Uri,
    pub headers: &'a HeaderMap,
    pub context: &'a CallerContext,
    pub credential: Option<&'a str>,
    pub browser_proof: Option<&'a crate::auth::relay::BrowserRelayProof>,
    pub peer_browser: Option<&'a crate::auth::relay::PeerBrowserReceipt>,
    pub capture_write_target: bool,
}

#[async_trait::async_trait]
pub(super) trait PublicAuthorization: Send + Sync {
    async fn authorize(
        &self,
        request: PublicRequest<'_>,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal>;

    async fn project_browser(
        &self,
        _proof: &crate::auth::relay::BrowserRelayProof,
        _method: &Method,
        _uri: &Uri,
    ) -> Result<crate::auth::relay::PeerBrowserClaim, StatusCode> {
        Err(StatusCode::SERVICE_UNAVAILABLE)
    }
}

pub(crate) struct PublicAccess {
    auth: Arc<crate::auth::AuthState>,
    access: RelayPublicAccess,
    #[cfg(test)]
    reads: Arc<AgentReadService>,
}

impl PublicAccess {
    pub(crate) fn new(
        auth: Arc<crate::auth::AuthState>,
        reads: Arc<AgentReadService>,
        access: Arc<ResourceAccessService>,
        adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    ) -> Arc<Self> {
        let files = AgentFileService::new(access.clone(), adapter.clone());
        let attachments = AgentAttachmentService::new(access.clone(), adapter);
        Arc::new(Self {
            auth,
            #[cfg(test)]
            reads: reads.clone(),
            access: RelayPublicAccess::new(reads, access, files, attachments),
        })
    }
}

#[async_trait::async_trait]
impl PublicAuthorization for PublicAccess {
    async fn authorize(
        &self,
        request: PublicRequest<'_>,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal> {
        let PublicRequest {
            id,
            method,
            uri,
            headers,
            context,
            credential,
            browser_proof,
            peer_browser,
            capture_write_target,
        } = request;
        let operation = service::operation(method, uri)?;
        if !relay_browser_match_order(
            browser_proof.map(|proof| proof.matches(method, uri)),
            || peer_browser.map(|proof| proof.matches(method, uri)),
        ) {
            return Err(StatusCode::UNAUTHORIZED.into());
        }
        let caller = crate::auth::relay::RelayCaller::verify(
            self.auth.clone(),
            headers,
            context,
            credential,
            browser_proof,
            peer_browser,
        )
        .await?;
        let target = self
            .access
            .authorize_selected(id, operation, context, credential, capture_write_target)
            .await?;
        caller.current().await.map_err(PublicRefusal::from)?;
        Ok(target)
    }

    async fn project_browser(
        &self,
        proof: &crate::auth::relay::BrowserRelayProof,
        method: &Method,
        uri: &Uri,
    ) -> Result<crate::auth::relay::PeerBrowserClaim, StatusCode> {
        proof.peer_claim(&self.auth, method, uri).await
    }
}

pub(super) fn refusal(error: PublicRefusal) -> Response {
    service::refusal(error, || {
        layer1_public::rest::account_deletion_problem(
            layer2_core::account_deletion::AccountDeletionError::InProgress,
        )
    })
}

#[cfg(test)]
#[path = "public_access/browser_tests.rs"]
mod browser_tests;

#[cfg(test)]
#[path = "public_access/custody_tests.rs"]
mod custody_tests;

#[cfg(test)]
#[path = "public_access/fixture.rs"]
pub(crate) mod fixture;

#[cfg(test)]
#[path = "public_access/standing_tests.rs"]
mod standing_tests;

#[cfg(test)]
#[path = "public_access/tests.rs"]
mod tests;
