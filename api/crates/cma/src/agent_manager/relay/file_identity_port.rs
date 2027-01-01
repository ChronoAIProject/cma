//! Accept file-preview authority only after verifying the exact owner hop.
use super::*;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use cma_conversation_service::{file_identity as preview, ownership};
use relay_diagnostics::RelayDiagnostic;

pub(super) use preview::HEADER;

pub(super) use cma_conversation_service::relay_http::VerifiedOwner;

pub(crate) struct ProjectedIdentity(HeaderValue);

impl From<ProjectedIdentity> for HeaderValue {
    fn from(projection: ProjectedIdentity) -> Self {
        projection.into_header()
    }
}

impl ProjectedIdentity {
    pub(super) fn into_header(self) -> HeaderValue {
        self.0
    }

    #[cfg(test)]
    pub(super) fn from_test_header(header: HeaderValue) -> Self {
        Self(header)
    }
}

pub(super) fn project<'a>(
    relay: &'a Relay,
    request: &Request,
    body: &[u8],
    proof: Option<&'a crate::auth::relay::BrowserRelayProof>,
) -> impl std::future::Future<Output = Result<Option<ProjectedIdentity>, Response>> + use<'a> {
    let proof = preview::projected_proof(
        request,
        relay.file_preview_peer_identity.get().is_some(),
        body.len(),
        proof,
    );
    let method = request.method().clone();
    let uri = request.uri().clone();
    async move {
        let Some(proof) = proof else {
            return Ok(None);
        };
        let policy = relay.public_access.get().ok_or_else(http::unavailable)?;
        let claim = policy
            .project_browser(proof, &method, &uri)
            .await
            .map_err(|status| status.into_response())?;
        preview::encode(&claim)
            .map(ProjectedIdentity)
            .map(Some)
            .map_err(|_| http::unavailable())
    }
}

pub(super) async fn receive(
    State(relay): State<Arc<Relay>>,
    mut request: Request,
    next: Next,
) -> Response {
    match preview::intake(&request, PROOF) {
        preview::PreviewIntake::Strip => {
            request.headers_mut().remove(HEADER);
            return next.run(request).await;
        }
        preview::PreviewIntake::Continue => return next.run(request).await,
        preview::PreviewIntake::Read => {}
        preview::PreviewIntake::Refuse => return StatusCode::FORBIDDEN.into_response(),
    }
    let Some(id) = http::agent_path(request.uri().path(), false) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let (parts, body) = request.into_parts();
    if preview::read_empty(body).await.is_err() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut request = Request::from_parts(parts, Body::empty());
    let mut diagnostic = relay_diagnostics::from_request(&request);
    let (verified, membership) = match relay
        .verify_peer(&request, &[], &id, diagnostic.as_mut())
        .await
    {
        Ok(proof) => proof,
        Err(refusal) => return refusal,
    };
    if !verified.issued_file_preview_identity() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if relay.coordinator.is_draining() {
        return read_refusal(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
    }
    let destination = match relay
        .destination_for_request(&id, None, Some(membership))
        .await
    {
        Ok(destination)
            if ownership::exact_ownership_token(&verified.owner, Some(&destination.token)) =>
        {
            destination
        }
        Ok(_) => {
            return read_refusal(
                diagnostic.as_ref(),
                Refusal::AuthorityChanged(AuthorityCheck::FilePreviewIdentity),
            )
        }
        Err(reason) if read_destination_changed(reason) => {
            return read_refusal(diagnostic.as_ref(), reason);
        }
        Err(reason) => return http::unavailable_with(diagnostic.as_ref(), reason),
    };
    let Some(claim) =
        preview::decode::<crate::auth::relay::PeerBrowserClaim>(&request.headers()[HEADER])
    else {
        return StatusCode::FORBIDDEN.into_response();
    };
    // The proof and nonce have already been consumed. The normal relay still
    // runs resource policy, capacity admission and the local owner fence.
    request.headers_mut().remove(HEADER);
    request.extensions_mut().insert(claim);
    request.extensions_mut().insert(VerifiedOwner(destination));
    next.run(request).await
}

impl Relay {
    pub(super) fn verify_peer<'a>(
        &'a self,
        request: &Request,
        bytes: &[u8],
        id: &AgentId,
        mut diagnostic: Option<&'a mut RelayDiagnostic>,
    ) -> impl std::future::Future<Output = Result<(authentication::Proof, MembershipSample), Response>>
           + use<'a> {
        let proof = (|| {
            let mut headers = request.headers().get_all(PROOF).iter();
            let raw = headers.next().filter(|_| headers.next().is_none())?;
            let verified = self
                .authentication
                .verify(
                    raw.to_str().ok()?,
                    request.method(),
                    request.uri(),
                    ingress::headers(request),
                    bytes,
                )
                .ok()?;
            if let Some(diagnostic) = diagnostic.as_mut() {
                diagnostic.correlate_hop(raw.as_bytes());
            }
            let owner = &verified.owner;
            let for_receiver = ownership::local_owner(
                &id.0,
                &self.coordinator.instance_id,
                ownership::borrow_owner_stamp(
                    &owner.agent_id.0,
                    &owner.instance_id,
                    owner.epoch,
                    owner.protocol,
                ),
            );
            Some((verified, for_receiver))
        })();
        async move {
            let Some((verified, for_receiver)) = proof else {
                return Err(relay_diagnostics::peer_live_forbidden(
                    diagnostic.as_deref(),
                    Refusal::PeerSignature,
                ));
            };
            if !for_receiver {
                return Err(http::unavailable_with(
                    diagnostic.as_deref(),
                    Refusal::AuthorityChanged(AuthorityCheck::SignedReceiver),
                ));
            }
            let started = tokio::time::Instant::now();
            let membership = match bounded(self.coordinator.store.membership()).await {
                Ok(membership) => membership,
                Err(_) => {
                    return Err(http::unavailable_with(
                        diagnostic.as_deref(),
                        Refusal::MembershipUnavailable,
                    ))
                }
            };
            if membership.require_compatible().is_err()
                || !membership.members.iter().any(|member| {
                    preview::preview_sender(
                        &verified.sender,
                        &member.instance_id,
                        member.expires_at_ms,
                        membership.now_ms,
                        member.draining,
                    )
                })
            {
                if let Some(diagnostic) = diagnostic {
                    diagnostic.record_status(Refusal::MembershipUnavailable, StatusCode::FORBIDDEN);
                }
                return Err(StatusCode::FORBIDDEN.into_response());
            }
            Ok((verified, (started, membership)))
        }
    }
}
