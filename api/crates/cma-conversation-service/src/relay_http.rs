use crate::ingress::RELAY_PROOF_HEADER as PROOF;
use crate::relay_authentication::{Authentication, Proof, RelayAuthenticationHost};
use crate::relay_capacity as capacity;
use crate::relay_diagnostics::{AuthorityCheck, RecoveryTrigger, Refusal};
use crate::relay_http_admission::{
    DrainRead, FileOwnerPlan, PeerRefusalPlan, PublicAccessPlan, RelayIngress, WriteReport,
    relay_browser_proof, relay_control_allowed, relay_file_owner, relay_handoff_drain,
    relay_ingress, relay_keep_body, relay_local_environment, relay_peer_refusal,
    relay_public_access, relay_public_needs_owner, relay_reject_missing_agent,
    relay_settings_deadline, relay_write_handoff, relay_write_report,
};
use crate::relay_http_rules::{
    AgentPath, OwnerDispatch, PeerProofPlan, RelayAvailability, RelayBodyClass, RelayOwnerToken,
    RelayRecovery, SettingsHop, UnavailableOwnerRoute, relay_agent_path, relay_agent_segment,
    relay_availability, relay_body_class, relay_internal_pool, relay_local_read,
    relay_missing_owner, relay_newer_owner, relay_owner_dispatch, relay_peer_proof, relay_recovery,
    relay_retarget, relay_settings_hop, relay_settings_path, relay_signed_owner,
};
use crate::relay_maintenance::Destination;
use crate::{body_intake, file_read, file_write, forward, ingress, queued_cancellation};
use cma_auth::auth::relay::BrowserRelayProof;
use layer2_core::AgentId;
use layer2_core::agent_ownership::{Membership, OwnershipCoordinator, OwnershipToken, bounded};
use layer2_core::sandbox::agent_filesystem::FileWriteTarget;
use std::sync::Arc;
use tokio::{sync::Semaphore, time::Instant};

const PREFIX: &str = "/internal/agent-manager/v1";

#[derive(Clone)]
pub struct VerifiedOwner(pub Destination);
use crate::handoff_recovery;
use crate::relay_diagnostics::{RelayDiagnostic, peer_live_forbidden, peer_live_refusal};
use axum::{
    body::Body,
    extract::Request,
    http::{Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, future::BoxFuture};

/// Supplies the serving listener's existing authority and transport effects.
#[async_trait::async_trait]
pub trait RelayHttpHost: Send + Sync + 'static {
    type Peer<'a>: forward::Peer<
            Destination = Destination,
            Diagnostic = RelayDiagnostic,
            Trigger = RecoveryTrigger,
            Permit = capacity::Permit,
            Claim = Self::Claim,
        > + Send
        + Sync
    where
        Self: 'a;

    type Claim: Send;

    const MAX_REQUEST_BODY: usize;
    const MAX_ATTACHMENT_BODY: usize;
    const MAX_FILE_BODY: usize;

    fn coordinator(&self) -> &OwnershipCoordinator;
    fn authentication(&self) -> &Authentication<Self::AuthenticationHost>;
    type AuthenticationHost: RelayAuthenticationHost;

    fn observation_route(&self, request: &Request) -> bool;
    async fn observe_request(&self, request: Request, next: Next) -> Response;
    async fn try_local_cancellation(&self, id: &AgentId, request: Request, next: Next) -> Response;
    fn authenticated(&self, request: &Request) -> bool;
    fn unauthenticated(&self) -> Response;
    fn settings_owner_routing(&self) -> bool;
    fn body_intake(&self, path: &str, method: &Method) -> &Arc<Semaphore>;
    fn capacity_refused(&self, observer: bool) -> Response;
    fn acquire(&self, class: capacity::Class) -> Result<capacity::Permit, ()>;
    async fn acquire_public(&self, class: capacity::Class) -> Result<capacity::Permit, ()>;
    fn diagnostic(&self, request: &Request) -> Option<RelayDiagnostic>;

    fn authorize_public<'a>(
        &'a self,
        id: &'a AgentId,
        request: &'a Request,
        diagnostic: Option<&'a RelayDiagnostic>,
        browser: Option<&'a BrowserRelayProof>,
        capture_write_target: bool,
    ) -> BoxFuture<'a, Result<Option<FileWriteTarget>, Response>>;

    fn verify_peer<'a>(
        &'a self,
        request: &Request,
        bytes: &[u8],
        id: &AgentId,
        diagnostic: Option<&'a mut RelayDiagnostic>,
    ) -> BoxFuture<'a, Result<(Proof, (Instant, Membership)), Response>>;

    async fn control_destination(&self, id: &AgentId) -> Result<Destination, ()>;
    async fn destination_for_request(
        &self,
        id: &AgentId,
        request: Option<uuid::Uuid>,
        membership: Option<(Instant, Membership)>,
    ) -> Result<Destination, Refusal>;
    async fn ingress_destination(
        &self,
        id: &AgentId,
        settings: Option<Instant>,
    ) -> Result<Destination, Refusal>;
    fn peer(&self) -> Self::Peer<'_>;
    fn forward_deadline(&self) -> Instant;
    fn mark_retained_skill(&self, request: &mut Request);
    fn peer_write_entered(&self, request: &Request, epoch: u64);

    fn project_file_identity<'a>(
        &'a self,
        request: &Request,
        bytes: &[u8],
        browser: Option<&'a BrowserRelayProof>,
    ) -> BoxFuture<'a, Result<Option<Self::Claim>, Response>>;

    async fn dispatch_read(&self, next: Next, request: Request, deadline_applies: bool)
    -> Response;
    async fn dispatch_conditional_write(&self, next: Next, request: Request) -> Response;
}

// formal: core — Apply the original settings cache header using the exact route. | crate::relay_http_rules::relay_settings_path
pub async fn route<Host: RelayHttpHost>(
    relay: Arc<Host>,
    request: Request,
    next: Next,
) -> Response {
    let settings = settings_patch(request.uri().path(), request.method());
    let mut response = route_request(relay, request, next, settings).await;
    if settings {
        // Owner and authorization failures can occur before the public handler.
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

// formal: no decision — Preserve the original boxed middleware future.
fn route_request<Host: RelayHttpHost>(
    relay: Arc<Host>,
    request: Request,
    next: Next,
    settings: bool,
) -> BoxFuture<'static, Response> {
    // Keep relay routing state out of the shared HTTP middleware poll frame.
    Box::pin(route_request_inner(relay, request, next, settings))
}

// formal: core — Route the original peer proof and owner. Forward the existing deadline to the lookups, then classify their separate success and first error branches. | crate::relay_http_rules::relay_signed_owner
async fn route_request_inner<Host: RelayHttpHost>(
    relay: Arc<Host>,
    mut request: Request,
    next: Next,
    settings: bool,
) -> Response {
    if let Some(ingress::RefusedBody(observer)) = request.extensions().get() {
        return relay.capacity_refused(*observer);
    }
    if relay.observation_route(&request) {
        return relay.observe_request(request, next).await;
    }
    let private = request.uri().path().starts_with(PREFIX);
    let proof = request.headers().get(PROOF).cloned();
    let file_read = !private && file_read::eligible(request.uri().path(), request.method());
    let cancellation = queued_cancellation::agent_id(&request);
    let is_cancellation = cancellation.is_some();
    let mut diagnostic = relay.diagnostic(&request);
    if let Some(id) = cancellation.as_ref().filter(|_| proof.is_none()) {
        return relay.try_local_cancellation(id, request, next).await;
    }
    let Some(id) = cancellation.or_else(|| agent_path(request.uri().path(), private)) else {
        return if relay_reject_missing_agent(private, proof.is_some()) {
            peer_live_forbidden(diagnostic.as_ref(), Refusal::InvalidAgent)
        } else {
            next.run(request).await
        };
    };
    // Settings still needs the local owner's write fence when routing is disabled.
    let local_settings = match relay_settings_hop(
        settings,
        !settings || relay.settings_owner_routing(),
        proof.is_some(),
    ) {
        SettingsHop::Usual => false,
        SettingsHop::Local => true,
        SettingsHop::RefusePeer => return StatusCode::FORBIDDEN.into_response(),
    };
    // Stop admits durable work locally and keeps its control permit through the reply.
    let direct = !private && proof.is_none();
    let stop = direct && capacity::local_stop(request.uri().path(), request.method());
    let entry = relay_ingress(private, proof.is_some(), stop, settings, false);
    let entry = match entry {
        RelayIngress::PublicHandler => relay_ingress(
            private,
            proof.is_some(),
            stop,
            settings,
            needs_owner(request.uri().path(), request.method()),
        ),
        other => other,
    };
    match entry {
        RelayIngress::LocalStop => {
            if !relay.authenticated(&request) {
                return next.run(request).await;
            }
            let Ok(permit) = relay.acquire_public(capacity::Class::Control).await else {
                return relay.capacity_refused(false);
            };
            return retain(next.run(request).await, permit);
        }
        RelayIngress::PublicHandler => return next.run(request).await,
        RelayIngress::AuthenticatedRoute => {}
    }
    if !private && !relay.authenticated(&request) {
        return relay.unauthenticated();
    }
    let class = capacity::class(request.uri().path(), request.method());
    let observer = class == capacity::Class::Observer;
    // A draining receiver must authenticate the signed hop before reporting
    // handoff. Public ingress and unrelated coordinator failures still refuse.
    let write_handoff_route = relay_write_handoff(
        relay.authentication().file_write_handoff_enabled(),
        private,
        request.method().as_str(),
        final_segment(request.uri().path()),
    );
    let draining = match relay_availability(
        file_read,
        write_handoff_route,
        settings,
        proof.is_some(),
        None,
        None,
    ) {
        RelayAvailability::CheckDraining => Some(relay.coordinator().is_draining()),
        _ => None,
    };
    let available = relay_availability(
        file_read,
        write_handoff_route,
        settings,
        proof.is_some(),
        draining,
        Some(relay.coordinator().is_ready()),
    );
    if available == RelayAvailability::Refuse {
        return unavailable_with(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
    }
    let body_limit = body_limit::<Host>(request.uri().path());
    let pool = relay.body_intake(request.uri().path(), request.method());
    let Ok(budget) = body_intake::take(pool, &mut request, body_limit) else {
        metrics::counter!("cma_relay_refusals_total", "class" => class.label(), "reason" => "body_budget").increment(1);
        return peer_live_refusal(
            diagnostic.as_ref(),
            Refusal::BodyBudgetExhausted,
            relay.capacity_refused(observer),
        );
    };
    let (parts, body) = request.into_parts();
    let Ok((bytes, _body_budget)) = body_intake::collect(body, budget).await else {
        return peer_live_refusal(
            diagnostic.as_ref(),
            Refusal::BodyTooLarge,
            StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        );
    };
    let mut request = Request::from_parts(parts, Body::from(bytes.clone()));
    // For settings writes and catalogue reads, this replica's middleware verified the browser.
    let browser_proof = request
        .extensions_mut()
        .remove::<BrowserRelayProof>()
        .filter(|_| {
            relay_browser_proof(
                settings,
                request.method().as_str(),
                public_operation(request.uri().path()),
                proof.is_some(),
            )
        });
    let file_write = write_handoff_route
        .then(|| file_write::eligible(request.uri().path(), request.method(), &bytes))
        .unwrap_or(false);
    let access_plan = relay_public_access(private, is_cancellation, file_write, proof.is_some());
    let write_target = match access_plan {
        PublicAccessPlan::Skip => None,
        PublicAccessPlan::Authorize | PublicAccessPlan::CaptureWrite => {
            match relay
                .authorize_public(
                    &id,
                    &request,
                    diagnostic.as_ref(),
                    browser_proof.as_ref(),
                    access_plan == PublicAccessPlan::CaptureWrite,
                )
                .await
            {
                Ok(target) => target,
                Err(refusal) => return refusal,
            }
        }
    };
    let file_owner = request.extensions_mut().remove::<VerifiedOwner>();
    let peer = match relay_peer_proof(file_owner.is_some(), private, proof) {
        PeerProofPlan::Verify(raw) => match relay
            .verify_peer(&request, &bytes, &id, diagnostic.as_mut())
            .await
        {
            Ok(verified) => Some((raw, verified)),
            Err(refusal) => return refusal,
        },
        PeerProofPlan::Missing => {
            return peer_live_forbidden(diagnostic.as_ref(), Refusal::PeerProofMissing);
        }
        PeerProofPlan::Continue => None,
    };
    let peer_arrival = peer.is_some();
    let admission = if relay_internal_pool(private, peer_arrival, file_owner.is_some()) {
        relay.acquire(class)
    } else {
        relay.acquire_public(class).await
    };
    let Ok(slot) = admission else {
        let response = relay.capacity_refused(observer);
        return if observer {
            peer_live_refusal(
                diagnostic.as_ref(),
                Refusal::ObserverSlotsExhausted,
                response,
            )
        } else {
            response
        };
    };
    let settings_deadline =
        relay_settings_deadline(settings, local_settings).then(|| relay.forward_deadline());
    let (destination, reports_handoff) = if let Some(VerifiedOwner(destination)) = file_owner {
        if !verified_file_owner(relay.as_ref(), &destination).await {
            return read_refusal(
                diagnostic.as_ref(),
                Refusal::AuthorityChanged(AuthorityCheck::VerifiedFileOwner),
            );
        }
        request.headers_mut().remove(PROOF);
        request.extensions_mut().insert(VerifiedPeer);
        (destination, true)
    } else if let Some((raw, (verified, membership))) = peer {
        let reports_handoff = file_read
            .then(|| verified.reports_file_handoff())
            .unwrap_or(false);
        let file_proof = file_write
            .then(|| verified.reports_file_write_handoff())
            .unwrap_or(false);
        let report = relay_write_report(file_write, settings, file_proof, None);
        let report = if report == WriteReport::ObserveSettings {
            relay_write_report(
                file_write,
                settings,
                file_proof,
                Some(verified.reports_settings_handoff()),
            )
        } else {
            report
        };
        let reports_write = report == WriteReport::Report;
        let writer = if relay_handoff_drain(reports_write, reports_handoff, None, None)
            == DrainRead::ObserveWriter
        {
            Some(relay.coordinator().is_draining())
        } else {
            None
        };
        let reader = if relay_handoff_drain(reports_write, reports_handoff, writer, None)
            == DrainRead::ObserveReader
        {
            Some(relay.coordinator().is_draining())
        } else {
            None
        };
        match relay_handoff_drain(reports_write, reports_handoff, writer, reader) {
            DrainRead::RefuseWriter => {
                return file_write::refusal(
                    unavailable_with(diagnostic.as_ref(), Refusal::CoordinatorNotReady),
                    relay.authentication().write_not_entered_tag(raw.as_bytes()),
                );
            }
            DrainRead::RefuseReader => {
                return read_refusal(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
            }
            _ => {}
        }
        let destination = if private
            && request
                .uri()
                .path()
                .starts_with("/internal/agent-manager/v1/control/")
        {
            if !relay_control_allowed(
                request.method().as_str(),
                request.method() == Method::HEAD && relay.settings_owner_routing(),
            ) {
                return StatusCode::FORBIDDEN.into_response();
            }
            relay
                .control_destination(&id)
                .await
                .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::ControlDestination))
        } else {
            let peer_live_id = diagnostic.as_ref().and_then(RelayDiagnostic::peer_live_id);
            relay
                .destination_for_request(&id, peer_live_id, Some(membership))
                .await
        };
        let destination = match destination {
            Ok(value) => value,
            Err(reason) => {
                let owner_lost = matches!(
                    reason,
                    Refusal::OwnerMissing
                        | Refusal::OwnerMemberUnavailable
                        | Refusal::AuthorityChanged(_)
                );
                let read_changed = read_destination_changed(reason);
                let not_ready = matches!(reason, Refusal::CoordinatorNotReady);
                let plan = relay_peer_refusal(
                    reports_write,
                    reports_handoff,
                    owner_lost,
                    read_changed,
                    not_ready,
                    None,
                );
                let plan = if plan == PeerRefusalPlan::CheckDraining {
                    relay_peer_refusal(
                        reports_write,
                        reports_handoff,
                        owner_lost,
                        read_changed,
                        not_ready,
                        Some(relay.coordinator().is_draining()),
                    )
                } else {
                    plan
                };
                return match plan {
                    PeerRefusalPlan::WriteReceipt => file_write::refusal(
                        unavailable_with(diagnostic.as_ref(), reason),
                        relay.authentication().write_not_entered_tag(raw.as_bytes()),
                    ),
                    PeerRefusalPlan::ReadReceipt => read_refusal(diagnostic.as_ref(), reason),
                    _ => unavailable_with(diagnostic.as_ref(), reason),
                };
            }
        };
        let route = relay_agent_path(
            private,
            private
                && request
                    .uri()
                    .path()
                    .starts_with("/internal/agent-manager/v1/control/"),
        );
        if !relay_signed_owner(
            token_parts(&verified.owner),
            token_parts(&destination.token),
            route,
        ) {
            let reason = Refusal::AuthorityChanged(AuthorityCheck::SignedOwnerToken);
            return match relay_peer_refusal(reports_write, reports_handoff, true, true, false, None)
            {
                PeerRefusalPlan::WriteReceipt => file_write::refusal(
                    unavailable_with(diagnostic.as_ref(), reason),
                    relay.authentication().write_not_entered_tag(raw.as_bytes()),
                ),
                PeerRefusalPlan::ReadReceipt => read_refusal(diagnostic.as_ref(), reason),
                _ => unavailable_with(diagnostic.as_ref(), reason),
            };
        }
        request.headers_mut().remove(PROOF);
        request.extensions_mut().insert(VerifiedPeer);
        if is_cancellation {
            request
                .extensions_mut()
                .insert(queued_cancellation::Charged);
        }
        (destination, reports_handoff)
    } else if relay_local_environment(
        request.method().as_str(),
        public_operation(request.uri().path()),
    ) {
        // The descriptor reads the authorized Sandbox. A signed hop above still
        // has to match its addressed owner during a mixed-version rollout.
        return retain(next.run(request).await, slot);
    } else {
        match relay.ingress_destination(&id, settings_deadline).await {
            Ok(value) => (value, false),
            Err(reason)
                if relay_local_read(file_read, bytes.len(), read_destination_changed(reason)) =>
            {
                return retain(next.run(request).await, slot);
            }
            Err(reason @ (Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable)) => {
                match relay_missing_owner(
                    request.method().as_str(),
                    operation_parts(request.uri().path()),
                ) {
                    UnavailableOwnerRoute::RetainedSkill => relay.mark_retained_skill(&mut request),
                    UnavailableOwnerRoute::Local => {}
                    UnavailableOwnerRoute::Refuse => {
                        return unavailable_with(diagnostic.as_ref(), reason);
                    }
                }
                return retain(next.run(request).await, slot);
            }
            Err(reason) => return unavailable_with(diagnostic.as_ref(), reason),
        }
    };
    let mut destination = destination;
    let mut retargeted = false;
    let (forwarded, deadline) = loop {
        let dispatch = relay_owner_dispatch(
            &destination.member.instance_id,
            &relay.coordinator().instance_id,
            local_settings,
            private,
        );
        if dispatch == OwnerDispatch::Local {
            let dispatch = destination.authority.run(async {
                relay.peer_write_entered(&request, destination.token.epoch);
                if file_write {
                    relay.dispatch_conditional_write(next, request).await
                } else {
                    relay.dispatch_read(next, request, file_read).await
                }
            });
            let result = match settings_deadline.filter(|_| retargeted) {
                Some(deadline) => match tokio::time::timeout_at(deadline, dispatch).await {
                    Ok(result) => result,
                    Err(_) => {
                        return unavailable_with(
                            diagnostic.as_ref(),
                            Refusal::HandoffRecoveryDeadline,
                        );
                    }
                },
                None => dispatch.await,
            };
            let response = result.unwrap_or_else(|_| {
                let reason = Refusal::AuthorityChanged(AuthorityCheck::ExecutionGuard);
                if reports_handoff {
                    read_refusal(diagnostic.as_ref(), reason)
                } else {
                    unavailable_with(diagnostic.as_ref(), reason)
                }
            });
            if let Some(diagnostic) = diagnostic.as_ref() {
                diagnostic.record_control_response(&response);
            }
            // One admission covers the owner response body, including live streams.
            return retain(response, slot);
        }
        if dispatch == OwnerDispatch::RefuseSettings {
            return unavailable_with(diagnostic.as_ref(), Refusal::OwnerNotLocal);
        }
        if dispatch == OwnerDispatch::RefusePeer {
            // A retryable typed refusal: the caller may land on the owner next.
            return peer_live_refusal(diagnostic.as_ref(), Refusal::OwnerNotLocal, unavailable());
        }
        let claim = match relay
            .project_file_identity(&request, &bytes, browser_proof.as_ref())
            .await
        {
            Ok(claim) => claim,
            Err(refusal) => return refusal,
        };
        let epoch = destination.token.epoch;
        let deadline = settings_deadline.unwrap_or_else(|| relay.forward_deadline());
        let forwarded = forward::send(
            &relay.peer(),
            destination,
            &request,
            bytes.as_ref(),
            claim,
            deadline,
            diagnostic.as_mut(),
        )
        .await;
        // Only the addressed receiver can certify that this exact PATCH did not
        // enter the handler. Never replay an ambiguous or already entered write.
        if !relay_retarget(
            settings_deadline.is_some(),
            peer_arrival,
            retargeted,
            matches!(forwarded, Err(forward::Failure::WriteNotEntered)),
        ) {
            break (forwarded, deadline);
        }
        retargeted = true;
        destination = match tokio::time::timeout_at(
            deadline,
            relay.ingress_destination(&id, settings_deadline),
        )
        .await
        {
            Ok(Ok(current)) if relay_newer_owner(epoch, current.token.epoch) => current,
            Ok(Err(reason)) => return unavailable_with(diagnostic.as_ref(), reason),
            _ => break (forwarded, deadline),
        };
    };
    let recovery = match relay_recovery(
        matches!(forwarded, Err(forward::Failure::WriteNotEntered)),
        write_target.is_some(),
        file_read,
    ) {
        RelayRecovery::RetainedWrite => {
            Some((RecoveryTrigger::VerifiedWriteNotEntered, write_target))
        }
        RelayRecovery::TryRead => {
            forward::handoff::<Host::Peer<'_>>(&forwarded).map(|trigger| (trigger, None))
        }
        RelayRecovery::Finish => None,
    };
    if let Some((trigger, write_target)) = recovery {
        return handoff_recovery::Recovery {
            permit: slot,
            deadline,
            write_target,
        }
        .run(
            &LocalRecovery {
                relay: relay.as_ref(),
                id: &id,
                diagnostic: diagnostic.as_ref(),
                trigger,
            },
            request,
            next,
        )
        .await;
    }
    forward::finish::<Host::Peer<'_>>(forwarded, slot, deadline, diagnostic.as_ref())
}

// formal: core — Refuse the first error and read current authority and Store only when the prior guard passes. | crate::relay_http_admission::relay_file_owner
async fn verified_file_owner<Host: RelayHttpHost>(relay: &Host, destination: &Destination) -> bool {
    let ready = relay.coordinator().is_ready();
    let current = match relay_file_owner(ready, None, None) {
        FileOwnerPlan::ReadCurrent => Some(destination.authority.is_current()),
        _ => return false,
    };
    let accepted = match relay_file_owner(ready, current, None) {
        FileOwnerPlan::CheckStore => Some(
            bounded(relay.coordinator().store.check(&destination.token))
                .await
                .is_ok(),
        ),
        _ => return false,
    };
    relay_file_owner(ready, current, accepted) == FileOwnerPlan::Use
}

struct LocalRecovery<'a, Host: RelayHttpHost> {
    relay: &'a Host,
    id: &'a AgentId,
    diagnostic: Option<&'a RelayDiagnostic>,
    trigger: RecoveryTrigger,
}

impl<Host: RelayHttpHost> handoff_recovery::RecoveryPort for LocalRecovery<'_, Host> {
    type Permit = capacity::Permit;

    // formal: no decision — Read coordinator readiness from the original host.
    fn ready(&self) -> bool {
        self.relay.coordinator().is_ready()
    }

    // formal: no decision — Forward the original authorization and response context.
    fn authorize<'a>(
        &'a self,
        request: &'a Request,
    ) -> BoxFuture<
        'a,
        Result<Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>, Response>,
    > {
        self.relay
            .authorize_public(self.id, request, self.diagnostic, None, false)
    }

    // formal: no decision — Return the original coordinator refusal.
    fn unavailable(&self) -> Response {
        unavailable_with(self.diagnostic, Refusal::CoordinatorNotReady)
    }

    // formal: no decision — Return the original elapsed handoff refusal.
    fn deadline_elapsed(&self) -> Response {
        unavailable_with(self.diagnostic, Refusal::HandoffRecoveryDeadline)
    }

    // formal: no decision — Supply the retained trigger and optional status to diagnostics.
    fn record(&self, status: Option<StatusCode>) {
        if let Some(diagnostic) = self.diagnostic {
            diagnostic.recovery(self.trigger, status);
        }
    }

    // formal: no decision — Retain the original permit and deadline through the response.
    fn retain(
        &self,
        response: Response,
        permit: Self::Permit,
        deadline: tokio::time::Instant,
    ) -> Response {
        retain_until(response, permit, Some(deadline))
    }
}

#[derive(Clone)]
pub struct VerifiedPeer;

// formal: core — Isolate the original Agent segment and apply its exact alphabet and size. | crate::relay_http_rules::relay_agent_segment
pub fn agent_path(path: &str, private: bool) -> Option<AgentId> {
    let prefix = match relay_agent_path(
        private,
        private && path.starts_with("/internal/agent-manager/v1/control/"),
    ) {
        AgentPath::Public => "/api/v1/agents/",
        AgentPath::PrivateControl => "/internal/agent-manager/v1/control/",
        AgentPath::PrivateLive => "/internal/agent-manager/v1/live/",
    };
    let id = path.strip_prefix(prefix)?.split('/').next()?;
    if !relay_agent_segment(id.as_bytes()) {
        return None;
    }
    Some(AgentId(id.into()))
}

// formal: no decision — Borrow the unmodified suffix from the exact public path.
fn public_operation(path: &str) -> Option<&str> {
    let (_, operation) = path.strip_prefix("/api/v1/agents/")?.split_once('/')?;
    Some(operation)
}

// formal: core — Keep OPTIONS exempt and apply the original exact owner route. | crate::relay_http_admission::relay_public_needs_owner
pub fn needs_owner(path: &str, method: &Method) -> bool {
    relay_public_needs_owner(method.as_str(), operation_parts(path))
}

// formal: no decision — Borrow the final segment only when the original path contains a slash.
fn final_segment(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(_, suffix)| suffix)
}

// formal: no decision — Borrow the existing operation and its optional full subpath.
fn operation_parts(path: &str) -> Option<(&str, Option<&str>)> {
    public_operation(path).map(|operation| {
        operation
            .split_once('/')
            .map_or((operation, None), |(name, suffix)| (name, Some(suffix)))
    })
}

// formal: core — Preserve original verb, Agent segment and operation suffix. | crate::relay_http_rules::relay_settings_path
pub fn settings_patch(path: &str, method: &axum::http::Method) -> bool {
    method == axum::http::Method::PATCH
        && path
            .strip_prefix("/api/v1/agents/")
            .and_then(|path| path.split_once('/'))
            .is_some_and(|(id, suffix)| relay_settings_path(method.as_str(), id, suffix))
}

// formal: core — Choose the original limit for the exact suffix. | crate::relay_http_rules::relay_body_class
pub fn body_limit<Host: RelayHttpHost>(path: &str) -> usize {
    match relay_body_class(final_segment(path)) {
        RelayBodyClass::Attachment => Host::MAX_ATTACHMENT_BODY,
        RelayBodyClass::File => Host::MAX_FILE_BODY,
        RelayBodyClass::Ordinary => Host::MAX_REQUEST_BODY,
    }
}

// formal: no decision — Construct the original fixed owner-unavailable response.
pub fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "1"), ("content-type", "application/problem+json")], axum::Json(serde_json::json!({
        "type":"about:blank", "title":"Agent owner unavailable", "status":503, "code":"agent_owner_unavailable"
    }))).into_response()
}

// formal: no decision — Record an optional diagnostic then return the same unavailable response.
pub fn unavailable_with(diagnostic: Option<&RelayDiagnostic>, reason: Refusal) -> Response {
    if let Some(diagnostic) = diagnostic {
        diagnostic.record(reason);
    }
    unavailable()
}

// formal: no decision — Forward the body and exact permit without a deadline.
pub fn retain(response: Response, permit: capacity::Permit) -> Response {
    retain_until(response, permit, None)
}

// formal: core — Keep the original permit through successful body frames and release it after error or timeout. | crate::relay_http_admission::relay_keep_body
pub fn retain_until(
    response: Response,
    permit: capacity::Permit,
    deadline: Option<tokio::time::Instant>,
) -> Response {
    let (parts, body) = response.into_parts();
    let stream = futures_util::stream::unfold(
        Some((http_body_util::BodyStream::new(body), permit)),
        move |state| async move {
            let (mut stream, permit) = state?;
            let frame = match deadline {
                Some(deadline) => match tokio::time::timeout_at(deadline, stream.next()).await {
                    Ok(frame) => frame?,
                    Err(_) => {
                        return Some((
                            Err(axum::Error::new(std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "owner relay deadline exceeded",
                            ))),
                            None,
                        ));
                    }
                },
                None => stream.next().await?,
            };
            let state = relay_keep_body(&frame).then_some((stream, permit));
            Some((frame, state))
        },
    );
    Response::from_parts(parts, Body::new(http_body_util::StreamBody::new(stream)))
}

// formal: core — Recover only after one of the existing authorized owner changes. | crate::file_read::destination_changed
fn read_destination_changed(reason: Refusal) -> bool {
    file_read::destination_changed(reason.as_str(), reason.authority_check())
}

// formal: core — Keep the existing typed read handoff response. | crate::file_read::file_read_marker
fn read_refusal(diagnostic: Option<&RelayDiagnostic>, reason: Refusal) -> Response {
    file_read::refusal(unavailable_with(diagnostic, reason))
}

// formal: no decision — Borrow the same four fields as the original ownership comparison.
fn token_parts(token: &OwnershipToken) -> RelayOwnerToken<'_> {
    RelayOwnerToken {
        agent: token.agent_id.as_str(),
        instance: &token.instance_id,
        epoch: token.epoch,
        protocol: token.protocol,
    }
}
