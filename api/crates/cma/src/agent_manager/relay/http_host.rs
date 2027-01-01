//! Connect Service relay routing to CMA's existing listener and Store adapters.
use super::*;
use axum::{
    extract::{Request, State},
    http::Method,
    middleware::Next,
    response::{IntoResponse, Response},
};
use cma_conversation_service::{
    relay_authentication::{Authentication, Proof},
    relay_http::RelayHttpHost,
};
use futures_util::future::BoxFuture;
use relay_diagnostics::RelayDiagnostic;
use tokio::time::Instant;

#[cfg(test)]
use cma_conversation_service::relay_http::needs_owner;
pub(super) use cma_conversation_service::relay_http::{
    VerifiedPeer, agent_path, retain, retain_until, settings_patch, unavailable, unavailable_with,
};

pub(super) async fn route(
    State(relay): State<Arc<Relay>>,
    request: Request,
    next: Next,
) -> Response {
    cma_conversation_service::relay_http::route(relay, request, next).await
}

pub(super) fn body_limit(path: &str) -> usize {
    cma_conversation_service::relay_http::body_limit::<Relay>(path)
}

#[async_trait::async_trait]
impl RelayHttpHost for Relay {
    type Peer<'a> = PeerTransport<'a>;
    type Claim = file_identity::ProjectedIdentity;
    type AuthenticationHost = authentication::RelayHost;

    const MAX_REQUEST_BODY: usize = crate::REQUEST_BODY_LIMIT_BYTES;
    const MAX_ATTACHMENT_BODY: usize =
        layer2_core::sandbox::agent_attachments::MAX_ATTACHMENT_BYTES;
    const MAX_FILE_BODY: usize =
        (layer3_adapter::MAX_AGENT_FILE_BYTES.div_ceil(3) * 4 + 4096) as usize;

    fn coordinator(&self) -> &OwnershipCoordinator {
        &self.coordinator
    }

    fn authentication(&self) -> &Authentication<Self::AuthenticationHost> {
        &self.authentication
    }

    fn observation_route(&self, request: &Request) -> bool {
        self.observation.get().is_some() && observation::eligible(request)
    }

    async fn observe_request(&self, request: Request, next: Next) -> Response {
        observation::route(self, request, next).await
    }

    async fn try_local_cancellation(&self, id: &AgentId, request: Request, next: Next) -> Response {
        queued_cancellation::try_local(
            &CancellationTransport(self),
            id,
            request,
            next,
            &self.control_body_budget,
            crate::REQUEST_BODY_LIMIT_BYTES,
        )
        .await
    }

    fn authenticated(&self, request: &Request) -> bool {
        request
            .extensions()
            .get::<layer1_public::AuthenticatedSubject>()
            .is_some()
    }

    fn unauthenticated(&self) -> Response {
        layer1_public::auth::NotAuthenticated.into_response()
    }

    fn settings_owner_routing(&self) -> bool {
        self.settings_owner_routing.get().is_some()
    }

    fn body_intake(&self, path: &str, method: &Method) -> &Arc<Semaphore> {
        Relay::body_intake(self, path, method)
    }

    fn capacity_refused(&self, observer: bool) -> Response {
        capacity::refused(observer)
    }

    fn acquire(&self, class: capacity::Class) -> Result<capacity::Permit, ()> {
        Relay::acquire(self, class)
    }

    async fn acquire_public(&self, class: capacity::Class) -> Result<capacity::Permit, ()> {
        Relay::acquire_public(self, class).await
    }

    fn diagnostic(&self, request: &Request) -> Option<RelayDiagnostic> {
        relay_diagnostics::from_request(request)
    }

    fn authorize_public<'a>(
        &'a self,
        id: &'a AgentId,
        request: &'a Request,
        diagnostic: Option<&'a RelayDiagnostic>,
        browser: Option<&'a crate::auth::relay::BrowserRelayProof>,
        capture_write_target: bool,
    ) -> BoxFuture<
        'a,
        Result<Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>, Response>,
    > {
        Box::pin(public_access::authorize_public(
            self,
            id,
            request,
            diagnostic,
            browser,
            capture_write_target,
        ))
    }

    fn verify_peer<'a>(
        &'a self,
        request: &Request,
        bytes: &[u8],
        id: &AgentId,
        diagnostic: Option<&'a mut RelayDiagnostic>,
    ) -> BoxFuture<'a, Result<(Proof, (Instant, Membership)), Response>> {
        Box::pin(Relay::verify_peer(self, request, bytes, id, diagnostic))
    }

    async fn control_destination(&self, id: &AgentId) -> Result<Destination, ()> {
        Relay::control_destination(self, id).await
    }

    async fn destination_for_request(
        &self,
        id: &AgentId,
        request: Option<uuid::Uuid>,
        membership: Option<(Instant, Membership)>,
    ) -> Result<Destination, Refusal> {
        Relay::destination_for_request(self, id, request, membership).await
    }

    async fn ingress_destination(
        &self,
        id: &AgentId,
        settings: Option<Instant>,
    ) -> Result<Destination, Refusal> {
        Relay::ingress_destination(self, id, settings).await
    }

    fn peer(&self) -> PeerTransport<'_> {
        self.peer_transport()
    }

    fn forward_deadline(&self) -> Instant {
        super::forward_deadline()
    }

    fn mark_retained_skill(&self, request: &mut Request) {
        request
            .extensions_mut()
            .insert(layer1_public::rest::RetainedSkillStatus);
    }

    fn peer_write_entered(&self, request: &Request, epoch: u64) {
        relay_diagnostics::peer_write_entered(request, epoch);
    }

    fn project_file_identity<'a>(
        &'a self,
        request: &Request,
        bytes: &[u8],
        browser: Option<&'a crate::auth::relay::BrowserRelayProof>,
    ) -> BoxFuture<'a, Result<Option<Self::Claim>, Response>> {
        Box::pin(file_identity::project(self, request, bytes, browser))
    }

    async fn dispatch_read(&self, next: Next, request: Request, file_read: bool) -> Response {
        file_read::run(
            next.run(request),
            file_read,
            layer3_adapter::file_receiver_retry::scope_read,
        )
        .await
    }

    async fn dispatch_conditional_write(&self, next: Next, request: Request) -> Response {
        layer3_adapter::file_receiver_retry::scope_conditional_write(next.run(request)).await
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
