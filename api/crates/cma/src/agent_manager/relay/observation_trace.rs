//! Opt-in branch telemetry for synthetic observation-open campaigns.
use super::{http, ingress, OwnershipToken, Relay, PROOF};
use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::Response,
};
use sha2::{Digest, Sha256};
use std::panic::Location;

#[derive(Clone, Copy)]
pub(super) enum Decision {
    ServiceMissing,
    CoordinatorNotReady,
    BodyBudget,
    CommandServiceMissing,
    IncarnationMissing,
    DestinationUnavailable,
    ObservationMemberUnavailable,
    DestinationDeadline,
    PeerOwnerMismatch,
    MembershipUnavailable,
    PeerReachedNonowner,
    SigningFailed,
    PeerTransportFailed,
    PeerAdmissionDeadline,
    AdmissionDecodeFailed,
}

impl Decision {
    const fn label(self) -> &'static str {
        match self {
            Self::ServiceMissing => "observation_service_missing",
            Self::CoordinatorNotReady => "coordinator_not_ready",
            Self::BodyBudget => "body_budget_unavailable",
            Self::CommandServiceMissing => "response_command_service_missing",
            Self::IncarnationMissing => "agent_incarnation_missing",
            Self::DestinationUnavailable => "destination_unavailable",
            Self::ObservationMemberUnavailable => "observation_member_unavailable",
            Self::DestinationDeadline => "destination_deadline",
            Self::PeerOwnerMismatch => "peer_owner_mismatch",
            Self::MembershipUnavailable => "membership_unavailable",
            Self::PeerReachedNonowner => "peer_reached_nonowner",
            Self::SigningFailed => "peer_signing_failed",
            Self::PeerTransportFailed => "peer_transport_failed",
            Self::PeerAdmissionDeadline => "peer_admission_deadline",
            Self::AdmissionDecodeFailed => "admission_decode_failed",
        }
    }
}

pub(super) struct OpenTrace {
    dispatch: tracing::Dispatch,
    request_hash: sha2::digest::Output<Sha256>,
    instance: Option<String>,
    has_peer_proof: bool,
    submit: bool,
    pub(super) peer_verified: bool,
}

impl OpenTrace {
    pub(super) fn reselected(&self, owner: &OwnershipToken) {
        tracing::debug!(
            target: "cma::agent_manager::observation_open",
            parent: None,
            request_sha256 = %format_args!("{:x}", self.request_hash),
            hop = "ingress",
            branch = "observation_member_reselected",
            read_owner = alias(&owner.instance_id),
            read_epoch = owner.epoch,
            "observation placement"
        );
    }

    pub(super) fn from_request(relay: &Relay, request: &Request) -> Option<Self> {
        if relay.observation_open_trace.get().is_none()
            || !tracing::enabled!(target: "cma::agent_manager::observation_open", tracing::Level::DEBUG)
        {
            return None;
        }
        let path = request.uri().path();
        let one_id = |id: &str| !id.is_empty() && !id.contains('/');
        let submit = request.method() == Method::POST
            && (path == "/api/v2/responses"
                || path
                    .strip_prefix("/api/v2/agents/")
                    .and_then(|tail| tail.strip_suffix("/responses"))
                    .is_some_and(one_id));
        let events = request.method() == Method::GET
            && path
                .strip_prefix("/api/v2/responses/")
                .and_then(|tail| tail.strip_suffix("/events"))
                .is_some_and(one_id);
        if !events && !submit {
            return None;
        }
        let request_id = layer1_public::rest::request_id_from_headers(ingress::headers(request))?;
        Some(Self {
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            request_hash: Sha256::digest(request_id.as_bytes()),
            instance: alias(&relay.coordinator.instance_id).map(str::to_owned),
            has_peer_proof: request.headers().contains_key(PROOF),
            submit,
            peer_verified: false,
        })
    }

    #[track_caller]
    pub(super) fn opened(&self, response: &Response, owner: &OwnershipToken) {
        if self.submit {
            self.record(
                "handled",
                "public_handler_returned",
                response.status(),
                Some(owner),
                None,
            );
        } else if !self.has_peer_proof
            && response.status() == StatusCode::OK
            && response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .is_some_and(|value| value == "text/event-stream")
        {
            self.record("opened", "sse_opened", StatusCode::OK, Some(owner), None);
        }
    }

    #[track_caller]
    pub(super) fn forwarded(&self, response: &Response, owner: &OwnershipToken) {
        if response.status() == StatusCode::SERVICE_UNAVAILABLE {
            // The status alone cannot identify the peer's public problem code.
            self.record(
                "forwarded",
                "peer_http_503",
                response.status(),
                Some(owner),
                None,
            );
        } else if self.submit {
            self.record(
                "forwarded",
                "peer_public_response",
                response.status(),
                Some(owner),
                None,
            );
        } else {
            self.opened(response, owner);
        }
    }

    #[track_caller]
    fn record(
        &self,
        outcome: &'static str,
        branch: &'static str,
        status: StatusCode,
        owner: Option<&OwnershipToken>,
        signed_epoch: Option<u64>,
    ) {
        let location = Location::caller();
        // The receiving peer returns an envelope before its inner handler is
        // polled. The response body must retain the request's subscriber.
        tracing::dispatcher::with_default(&self.dispatch, || {
            tracing::debug!(
                target: "cma::agent_manager::observation_open",
                parent: None,
                request_sha256 = %format_args!("{:x}", self.request_hash),
                hop = if self.has_peer_proof { "receiving_peer" } else { "ingress" },
                peer_verified = self.peer_verified,
                route = if self.submit { "response_submit" } else { "response_events" },
                instance = self.instance.as_deref(),
                outcome,
                branch,
                source_file = location.file(),
                source_line = location.line(),
                http_status = status.as_u16(),
                read_owner = owner.and_then(|token| alias(&token.instance_id)),
                read_epoch = owner.map(|token| token.epoch),
                signed_epoch,
                "observation open"
            )
        });
    }
}

fn alias(instance: &str) -> Option<&str> {
    (!instance.is_empty()
        && instance.len() <= 128
        && instance
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')))
    .then_some(instance)
}

#[track_caller]
pub(super) fn body_capacity(trace: Option<&OpenTrace>, observer: bool) -> Response {
    if let Some(trace) = trace {
        trace.record(
            "refused",
            Decision::BodyBudget.label(),
            StatusCode::TOO_MANY_REQUESTS,
            None,
            None,
        );
    }
    super::capacity::refused(observer)
}

#[track_caller]
pub(super) fn refuse(
    trace: Option<&OpenTrace>,
    decision: Decision,
    owner: Option<&OwnershipToken>,
    signed_epoch: Option<u64>,
) -> Response {
    if let Some(trace) = trace {
        trace.record(
            "refused",
            decision.label(),
            StatusCode::SERVICE_UNAVAILABLE,
            owner,
            signed_epoch,
        );
    }
    http::unavailable()
}
