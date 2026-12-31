use super::*;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use cma_conversation_service::handoff_recovery;
use futures_util::{future::BoxFuture, StreamExt};
use relay_diagnostics::{peer_live_forbidden, peer_live_refusal, RelayDiagnostic};

pub(super) use public_access::authorize_public;

pub(super) async fn route(
    State(relay): State<Arc<Relay>>,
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

fn route_request(
    relay: Arc<Relay>,
    request: Request,
    next: Next,
    settings: bool,
) -> BoxFuture<'static, Response> {
    // Keep relay routing state out of the shared HTTP middleware poll frame.
    Box::pin(route_request_inner(relay, request, next, settings))
}

async fn route_request_inner(
    relay: Arc<Relay>,
    mut request: Request,
    next: Next,
    settings: bool,
) -> Response {
    if let Some(ingress::RefusedBody(observer)) = request.extensions().get() {
        return capacity::refused(*observer);
    }
    if relay.observation.get().is_some() && observation::eligible(&request) {
        return observation::route(&relay, request, next).await;
    }
    let private = request.uri().path().starts_with(PREFIX);
    let proof = request.headers().get(PROOF).cloned();
    let file_read = !private && file_read::eligible(request.uri().path(), request.method());
    let cancellation = queued_cancellation::agent_id(&request);
    let is_cancellation = cancellation.is_some();
    let mut diagnostic = relay_diagnostics::from_request(&request);
    if let Some(id) = cancellation.as_ref().filter(|_| proof.is_none()) {
        return queued_cancellation::try_local(
            &CancellationTransport(&relay),
            id,
            request,
            next,
            &relay.control_body_budget,
            crate::REQUEST_BODY_LIMIT_BYTES,
        )
        .await;
    }
    let Some(id) = cancellation.or_else(|| agent_path(request.uri().path(), private)) else {
        return if private || proof.is_some() {
            peer_live_forbidden(diagnostic.as_ref(), Refusal::InvalidAgent)
        } else {
            next.run(request).await
        };
    };
    // Settings still needs the local owner's write fence when routing is disabled.
    let local_settings = settings && relay.settings_owner_routing.get().is_none();
    if local_settings && proof.is_some() {
        // An enabled ingress can reach a replica with this rollout still disabled.
        return StatusCode::FORBIDDEN.into_response();
    }
    // Stop admits durable work locally and keeps its control permit through the reply.
    if !private && proof.is_none() && capacity::local_stop(request.uri().path(), request.method()) {
        if request
            .extensions()
            .get::<layer1_public::AuthenticatedSubject>()
            .is_none()
        {
            return next.run(request).await;
        }
        let Ok(permit) = relay.acquire_public(capacity::Class::Control).await else {
            return capacity::refused(false);
        };
        return retain(next.run(request).await, permit);
    }
    if !private
        && proof.is_none()
        && !settings
        && !needs_owner(request.uri().path(), request.method())
    {
        return next.run(request).await;
    }
    if !private
        && request
            .extensions()
            .get::<layer1_public::AuthenticatedSubject>()
            .is_none()
    {
        return layer1_public::auth::NotAuthenticated.into_response();
    }
    let class = capacity::class(request.uri().path(), request.method());
    let observer = class == capacity::Class::Observer;
    // A draining receiver must authenticate the signed hop before reporting
    // handoff. Public ingress and unrelated coordinator failures still refuse.
    let write_handoff_route = relay.authentication.file_write_handoff_enabled()
        && !private
        && request.method() == axum::http::Method::POST
        && request.uri().path().ends_with("/files");
    let draining_peer = (file_read || write_handoff_route || settings)
        && proof.is_some()
        && relay.coordinator.is_draining();
    if !relay.coordinator.is_ready() && !draining_peer {
        return unavailable_with(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
    }
    let body_limit = body_limit(request.uri().path());
    let pool = relay.body_intake(request.uri().path(), request.method());
    let Ok(budget) = body_intake::take(pool, &mut request, body_limit) else {
        metrics::counter!("cma_relay_refusals_total", "class" => class.label(), "reason" => "body_budget").increment(1);
        return peer_live_refusal(
            diagnostic.as_ref(),
            Refusal::BodyBudgetExhausted,
            capacity::refused(observer),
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
        .remove::<crate::auth::relay::BrowserRelayProof>()
        .filter(|_| {
            settings
                || (request.method() == Method::GET
                    && public_operation(request.uri().path()) == Some("models"))
                || proof.is_none()
        });
    let file_write =
        write_handoff_route && file_write::eligible(request.uri().path(), request.method(), &bytes);
    let write_target = if !private && !is_cancellation {
        match authorize_public(
            &relay,
            &id,
            &request,
            diagnostic.as_ref(),
            browser_proof.as_ref(),
            file_write && proof.is_none(),
        )
        .await
        {
            Ok(target) => target,
            Err(refusal) => return refusal,
        }
    } else {
        None
    };
    let file_owner = request
        .extensions_mut()
        .remove::<file_identity::VerifiedOwner>();
    let peer = match (file_owner.is_some(), proof) {
        (false, Some(raw)) => match relay
            .verify_peer(&request, &bytes, &id, diagnostic.as_mut())
            .await
        {
            Ok(verified) => Some((raw, verified)),
            Err(refusal) => return refusal,
        },
        (false, None) if private => {
            return peer_live_forbidden(diagnostic.as_ref(), Refusal::PeerProofMissing);
        }
        _ => None,
    };
    let admission = if private || peer.is_some() || file_owner.is_some() {
        relay.acquire(class)
    } else {
        relay.acquire_public(class).await
    };
    let Ok(slot) = admission else {
        let response = capacity::refused(observer);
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
    let settings_deadline = (settings && !local_settings).then(forward_deadline);
    let may_retarget = settings_deadline.is_some() && peer.is_none();
    let (destination, reports_handoff) = if let Some(file_identity::VerifiedOwner(destination)) =
        file_owner
    {
        if !relay.coordinator.is_ready()
            || !destination.authority.is_current()
            || bounded(relay.coordinator.store.check(&destination.token))
                .await
                .is_err()
        {
            return read_refusal(
                diagnostic.as_ref(),
                Refusal::AuthorityChanged(AuthorityCheck::VerifiedFileOwner),
            );
        }
        request.headers_mut().remove(PROOF);
        request.extensions_mut().insert(VerifiedPeer);
        (destination, true)
    } else if let Some((raw, (verified, membership))) = peer {
        let reports_handoff = file_read && verified.reports_file_handoff();
        let reports_write = (file_write && verified.reports_file_write_handoff())
            || (settings && verified.reports_settings_handoff());
        if reports_write && relay.coordinator.is_draining() {
            return file_write::refusal(
                unavailable_with(diagnostic.as_ref(), Refusal::CoordinatorNotReady),
                relay.authentication.write_not_entered_tag(raw.as_bytes()),
            );
        }
        if reports_handoff && relay.coordinator.is_draining() {
            return read_refusal(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
        }
        let destination = if private
            && request
                .uri()
                .path()
                .starts_with("/internal/agent-manager/v1/control/")
        {
            if request.method() == Method::HEAD && relay.settings_owner_routing.get().is_none() {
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
            Err(
                reason @ (Refusal::OwnerMissing
                | Refusal::OwnerMemberUnavailable
                | Refusal::AuthorityChanged(_)),
            ) if reports_write => {
                return file_write::refusal(
                    unavailable_with(diagnostic.as_ref(), reason),
                    relay.authentication.write_not_entered_tag(raw.as_bytes()),
                );
            }
            Err(reason) if reports_handoff && read_destination_changed(reason) => {
                return read_refusal(diagnostic.as_ref(), reason);
            }
            Err(Refusal::CoordinatorNotReady)
                if reports_handoff && relay.coordinator.is_draining() =>
            {
                return read_refusal(diagnostic.as_ref(), Refusal::CoordinatorNotReady);
            }
            Err(reason) => return unavailable_with(diagnostic.as_ref(), reason),
        };
        if destination.token != verified.owner
            && !(verified.owner.epoch == 0
                && private
                && request
                    .uri()
                    .path()
                    .starts_with("/internal/agent-manager/v1/control/")
                && destination.token.instance_id == verified.owner.instance_id)
        {
            let reason = Refusal::AuthorityChanged(AuthorityCheck::SignedOwnerToken);
            if reports_write {
                return file_write::refusal(
                    unavailable_with(diagnostic.as_ref(), reason),
                    relay.authentication.write_not_entered_tag(raw.as_bytes()),
                );
            }
            return if reports_handoff {
                read_refusal(diagnostic.as_ref(), reason)
            } else {
                unavailable_with(diagnostic.as_ref(), reason)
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
    } else if request.method() == axum::http::Method::GET
        && public_operation(request.uri().path()) == Some("environment")
    {
        // The descriptor reads the authorized Sandbox. A signed hop above still
        // has to match its addressed owner during a mixed-version rollout.
        return retain(next.run(request).await, slot);
    } else {
        match relay.ingress_destination(&id, settings_deadline).await {
            Ok(value) => (value, false),
            Err(reason) if file_read && bytes.is_empty() && read_destination_changed(reason) => {
                return retain(next.run(request).await, slot);
            }
            Err(reason @ (Refusal::OwnerMissing | Refusal::OwnerMemberUnavailable)) => {
                match (request.method(), public_operation(request.uri().path())) {
                    (&Method::GET | &Method::HEAD, Some("skills")) => {
                        request
                            .extensions_mut()
                            .insert(layer1_public::rest::RetainedSkillStatus);
                    }
                    (&Method::GET | &Method::HEAD, Some("models")) => {}
                    (_, Some(op)) if op == "files" || op.starts_with("files/") => {}
                    _ => return unavailable_with(diagnostic.as_ref(), reason),
                }
                return retain(next.run(request).await, slot);
            }
            Err(reason) => return unavailable_with(diagnostic.as_ref(), reason),
        }
    };
    let mut destination = destination;
    let mut retargeted = false;
    let (forwarded, deadline) = loop {
        if destination.member.instance_id == relay.coordinator.instance_id {
            let dispatch = destination.authority.run(async {
                relay_diagnostics::peer_write_entered(&request, destination.token.epoch);
                if file_write {
                    layer3_adapter::file_receiver_retry::scope_conditional_write(next.run(request))
                        .await
                } else {
                    file_read::run(
                        next.run(request),
                        file_read,
                        layer3_adapter::file_receiver_retry::scope_read,
                    )
                    .await
                }
            });
            let result = match settings_deadline.filter(|_| retargeted) {
                Some(deadline) => match tokio::time::timeout_at(deadline, dispatch).await {
                    Ok(result) => result,
                    Err(_) => {
                        return unavailable_with(
                            diagnostic.as_ref(),
                            Refusal::HandoffRecoveryDeadline,
                        )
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
        if local_settings {
            return unavailable_with(diagnostic.as_ref(), Refusal::OwnerNotLocal);
        }
        if private {
            // A retryable typed refusal: the caller may land on the owner next.
            return peer_live_refusal(diagnostic.as_ref(), Refusal::OwnerNotLocal, unavailable());
        }
        let claim =
            match file_identity::project(&relay, &request, &bytes, browser_proof.as_ref()).await {
                Ok(claim) => claim,
                Err(refusal) => return refusal,
            };
        let epoch = destination.token.epoch;
        let deadline = settings_deadline.unwrap_or_else(forward_deadline);
        let forwarded = forward::send(
            &PeerTransport(&relay),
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
        if !may_retarget
            || retargeted
            || !matches!(forwarded, Err(forward::Failure::WriteNotEntered))
        {
            break (forwarded, deadline);
        }
        retargeted = true;
        destination = match tokio::time::timeout_at(
            deadline,
            relay.ingress_destination(&id, settings_deadline),
        )
        .await
        {
            Ok(Ok(current)) if current.token.epoch > epoch => current,
            Ok(Err(reason)) => return unavailable_with(diagnostic.as_ref(), reason),
            _ => break (forwarded, deadline),
        };
    };
    let recovery = match &forwarded {
        Err(forward::Failure::WriteNotEntered) if write_target.is_some() => Some((
            relay_diagnostics::RecoveryTrigger::VerifiedWriteNotEntered,
            write_target,
        )),
        _ if file_read => {
            forward::handoff::<PeerTransport>(&forwarded).map(|trigger| (trigger, None))
        }
        _ => None,
    };
    if let Some((trigger, write_target)) = recovery {
        return handoff_recovery::Recovery {
            permit: slot,
            deadline,
            write_target,
        }
        .run(
            &LocalRecovery {
                relay: &relay,
                id: &id,
                diagnostic: diagnostic.as_ref(),
                trigger,
            },
            request,
            next,
        )
        .await;
    }
    forward::finish::<PeerTransport>(forwarded, slot, deadline, diagnostic.as_ref())
}

struct LocalRecovery<'a> {
    relay: &'a Relay,
    id: &'a AgentId,
    diagnostic: Option<&'a RelayDiagnostic>,
    trigger: relay_diagnostics::RecoveryTrigger,
}

impl handoff_recovery::RecoveryPort for LocalRecovery<'_> {
    type Permit = capacity::Permit;

    fn ready(&self) -> bool {
        self.relay.coordinator.is_ready()
    }

    fn authorize<'a>(
        &'a self,
        request: &'a Request,
    ) -> BoxFuture<
        'a,
        Result<Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>, Response>,
    > {
        Box::pin(authorize_public(
            self.relay,
            self.id,
            request,
            self.diagnostic,
            None,
            false,
        ))
    }

    fn unavailable(&self) -> Response {
        unavailable_with(self.diagnostic, Refusal::CoordinatorNotReady)
    }

    fn deadline_elapsed(&self) -> Response {
        unavailable_with(self.diagnostic, Refusal::HandoffRecoveryDeadline)
    }

    fn record(&self, status: Option<StatusCode>) {
        if let Some(diagnostic) = self.diagnostic {
            diagnostic.recovery(self.trigger, status);
        }
    }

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
pub(super) struct VerifiedPeer;

pub(super) fn agent_path(path: &str, private: bool) -> Option<AgentId> {
    let prefix = if private {
        if path.starts_with("/internal/agent-manager/v1/control/") {
            "/internal/agent-manager/v1/control/"
        } else {
            "/internal/agent-manager/v1/live/"
        }
    } else {
        "/api/v1/agents/"
    };
    let id = path.strip_prefix(prefix)?.split('/').next()?;
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Some(AgentId(id.into()))
}

fn public_operation(path: &str) -> Option<&str> {
    let (_, operation) = path.strip_prefix("/api/v1/agents/")?.split_once('/')?;
    Some(operation)
}

fn needs_owner(path: &str, method: &axum::http::Method) -> bool {
    if method == axum::http::Method::OPTIONS {
        return false;
    }
    let Some(suffix) = public_operation(path) else {
        return false;
    };
    matches!(
        suffix,
        "recover-worktree"
            | "skills"
            | "models"
            | "environment"
            | "attachments"
            | "files"
            | "browser"
    ) || (method == axum::http::Method::PATCH && suffix == "preferences")
        || suffix.starts_with("files/")
        || suffix == "browser/control"
}

pub(super) fn settings_patch(path: &str, method: &axum::http::Method) -> bool {
    method == axum::http::Method::PATCH
        && path
            .strip_prefix("/api/v1/agents/")
            .and_then(|path| path.split_once('/'))
            .is_some_and(|(id, suffix)| !id.is_empty() && suffix == "settings")
}

pub(super) fn body_limit(path: &str) -> usize {
    if path.ends_with("/attachments") {
        layer2_core::sandbox::agent_attachments::MAX_ATTACHMENT_BYTES
    } else if path.ends_with("/files") {
        (layer3_adapter::MAX_AGENT_FILE_BYTES.div_ceil(3) * 4 + 4096) as usize
    } else {
        crate::REQUEST_BODY_LIMIT_BYTES
    }
}

pub(super) fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "1"), ("content-type", "application/problem+json")], axum::Json(serde_json::json!({
        "type":"about:blank", "title":"Agent owner unavailable", "status":503, "code":"agent_owner_unavailable"
    }))).into_response()
}

pub(super) fn unavailable_with(diagnostic: Option<&RelayDiagnostic>, reason: Refusal) -> Response {
    if let Some(diagnostic) = diagnostic {
        diagnostic.record(reason);
    }
    unavailable()
}

pub(super) fn retain(response: Response, permit: capacity::Permit) -> Response {
    retain_until(response, permit, None)
}

pub(super) fn retain_until(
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
                        ))
                    }
                },
                None => stream.next().await?,
            };
            let state = frame.is_ok().then_some((stream, permit));
            Some((frame, state))
        },
    );
    Response::from_parts(parts, Body::new(http_body_util::StreamBody::new(stream)))
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
