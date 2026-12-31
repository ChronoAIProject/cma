//! Opt-in branch telemetry for synthetic observation-open campaigns.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_trace_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Decision {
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TracePath {
    Ignore,
    Submit,
    Events,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceEvent {
    Silent,
    Submitted,
    Opened,
    Forwarded,
    PeerUnavailable,
}

// Rule — A peer alias may be logged only when all its bytes are supported and it occupies one to 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trace_alias_rule(bytes, result)))]
pub fn trace_alias(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= bytes@.len() <= 128, index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> trace_alias_octet(#[trigger] bytes@[i]),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'a' <= byte && byte <= b'z')
            || (b'A' <= byte && byte <= b'Z')
            || (b'0' <= byte && byte <= b'9')
            || byte == b'-'
            || byte == b'_'
            || byte == b'.')
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Capture only public response submissions and a single response event stream. Preserve the raw escaped identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trace_route_rule(verb, first, api, version, collection, id, operation, result)))]
pub fn trace_route(
    verb: &str,
    first: &str,
    api: &str,
    version: &str,
    collection: &str,
    id: Option<&str>,
    operation: Option<&str>,
) -> TracePath {
    if !first.is_empty() || api != "api" || version != "v2" {
        return TracePath::Ignore;
    }
    if verb == "POST" && collection == "responses" && id.is_none() && operation.is_none() {
        return TracePath::Submit;
    }
    let (Some(value), Some(end)) = (id, operation) else {
        return TracePath::Ignore;
    };
    if value.is_empty() {
        return TracePath::Ignore;
    }
    if verb == "GET" && collection == "responses" && end == "events" {
        TracePath::Events
    } else if verb == "POST" && collection == "agents" && end == "responses" {
        TracePath::Submit
    } else {
        TracePath::Ignore
    }
}

// Rule — Forwarded 503s outrank submissions. Only a successful unsigned event stream may emit the open observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trace_event_rule(forwarded, submit, proof_present, status, mime, result)))]
pub fn trace_event(
    forwarded: bool,
    submit: bool,
    proof_present: bool,
    status: u16,
    mime: Option<&str>,
) -> TraceEvent {
    if forwarded && status == 503 {
        TraceEvent::PeerUnavailable
    } else if submit {
        if forwarded {
            TraceEvent::Forwarded
        } else {
            TraceEvent::Submitted
        }
    } else if !proof_present
        && status == 200
        && matches!(mime, Some(value) if value == "text/event-stream")
    {
        TraceEvent::Opened
    } else {
        TraceEvent::Silent
    }
}

// Rule — Each refusal owns its stable diagnostic label without exposing any peer problem message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures branch_label_rule(decision, result)))]
pub fn branch_label(decision: Decision) -> &'static str {
    match decision {
        Decision::ServiceMissing => "observation_service_missing",
        Decision::CoordinatorNotReady => "coordinator_not_ready",
        Decision::BodyBudget => "body_budget_unavailable",
        Decision::CommandServiceMissing => "response_command_service_missing",
        Decision::IncarnationMissing => "agent_incarnation_missing",
        Decision::DestinationUnavailable => "destination_unavailable",
        Decision::ObservationMemberUnavailable => "observation_member_unavailable",
        Decision::DestinationDeadline => "destination_deadline",
        Decision::PeerOwnerMismatch => "peer_owner_mismatch",
        Decision::MembershipUnavailable => "membership_unavailable",
        Decision::PeerReachedNonowner => "peer_reached_nonowner",
        Decision::SigningFailed => "peer_signing_failed",
        Decision::PeerTransportFailed => "peer_transport_failed",
        Decision::PeerAdmissionDeadline => "peer_admission_deadline",
        Decision::AdmissionDecodeFailed => "admission_decode_failed",
    }
}

// Rule — A peer proof selects the receiving view independently of its later verification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trace_hop_rule(peer, result)))]
pub fn trace_hop(peer: bool) -> &'static str {
    if peer {
        "receiving_peer"
    } else {
        "ingress"
    }
}

// Rule — The request operation chooses the submission or event label independently of the returned status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trace_operation_rule(submit, result)))]
pub fn trace_operation(submit: bool) -> &'static str {
    if submit {
        "response_submit"
    } else {
        "response_events"
    }
}

use crate::ingress;
use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use layer2_core::agent_ownership::OwnershipToken;
use sha2::{Digest, Sha256};
use std::panic::Location;

pub struct OpenTrace {
    dispatch: tracing::Dispatch,
    request_hash: sha2::digest::Output<Sha256>,
    instance: Option<String>,
    has_peer_proof: bool,
    submit: bool,
    peer_verified: bool,
}

impl OpenTrace {
    // formal: no decision — Publish the verified receipt seen by the caller.
    pub fn record_peer_verified(&mut self) {
        self.peer_verified = true;
    }

    // formal: core — The replacement uses only its bounded alias and epoch. | observation_trace::trace_alias
    pub fn reselected(&self, owner: &OwnershipToken) {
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

    // formal: core — The application supplies trace policy and HTTP request identity. Split at fixed URI separators without decoding the identifier. | observation_trace::trace_route
    pub fn from_request(
        enabled: bool,
        request: &Request,
        instance: &str,
        peer_header: &'static str,
        request_id: fn(&HeaderMap) -> Option<&str>,
    ) -> Option<Self> {
        if !enabled
            || !tracing::enabled!(target: "cma::agent_manager::observation_open", tracing::Level::DEBUG)
        {
            return None;
        }
        let mut parts = request.uri().path().splitn(6, '/');
        let selected = trace_route(
            request.method().as_str(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next(),
            parts.next(),
        );
        let submit = match selected {
            TracePath::Submit => true,
            TracePath::Events => false,
            TracePath::Ignore => return None,
        };
        let request_id = request_id(ingress::headers(request))?;
        Some(Self {
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            request_hash: Sha256::digest(request_id.as_bytes()),
            instance: alias(instance).map(str::to_owned),
            has_peer_proof: request.headers().contains_key(peer_header),
            submit,
            peer_verified: false,
        })
    }

    #[track_caller]
    // formal: core — Record the direct response under its original dispatch. | observation_trace::trace_event
    pub fn opened(&self, response: &Response, owner: Option<&OwnershipToken>) {
        self.completed(false, response, owner);
    }

    #[track_caller]
    // formal: core — A forwarded response retains the selected owner's epoch. | observation_trace::trace_event
    pub fn forwarded(&self, response: &Response, owner: &OwnershipToken) {
        self.completed(true, response, Some(owner));
    }

    #[track_caller]
    // formal: core — Supply the raw MIME field without normalizing case or parameters. | observation_trace::trace_event
    fn completed(&self, forwarded: bool, response: &Response, owner: Option<&OwnershipToken>) {
        let media = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok());
        let status = response.status();
        let (outcome, branch) = match trace_event(
            forwarded,
            self.submit,
            self.has_peer_proof,
            status.as_u16(),
            media,
        ) {
            TraceEvent::Submitted => ("handled", "public_handler_returned"),
            TraceEvent::Opened => ("opened", "sse_opened"),
            TraceEvent::PeerUnavailable => ("forwarded", "peer_http_503"),
            TraceEvent::Forwarded => ("forwarded", "peer_public_response"),
            TraceEvent::Silent => return,
        };
        self.record(outcome, branch, status, owner, None);
    }

    #[track_caller]
    // formal: core — Preserve dispatcher and source location with the original request digest and approved owner alias. | observation_trace::trace_hop
    fn record(
        &self,
        outcome: &'static str,
        branch: &'static str,
        status: StatusCode,
        owner: Option<&OwnershipToken>,
        signed_epoch: Option<u64>,
    ) {
        let location = Location::caller();
        let hop = trace_hop(self.has_peer_proof);
        let route = trace_operation(self.submit);
        // The receiving peer returns an envelope before its inner handler is
        // polled. The response body must retain the request's subscriber.
        tracing::dispatcher::with_default(&self.dispatch, || {
            tracing::debug!(
                target: "cma::agent_manager::observation_open",
                parent: None,
                request_sha256 = %format_args!("{:x}", self.request_hash),
                hop,
                peer_verified = self.peer_verified,
                route,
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

// formal: core — Borrow only names that fit the public representation. | observation_trace::trace_alias
fn alias(instance: &str) -> Option<&str> {
    trace_alias(instance.as_bytes()).then_some(instance)
}

#[track_caller]
// formal: core — Record the exact refusal on the captured dispatcher, then return the supplied typed unavailable response. | observation_trace::branch_label
pub fn refuse(
    trace: Option<&OpenTrace>,
    decision: Decision,
    owner: Option<&OwnershipToken>,
    signed_epoch: Option<u64>,
    unavailable: fn() -> Response,
) -> Response {
    if let Some(trace) = trace {
        trace.record(
            "refused",
            branch_label(decision),
            StatusCode::SERVICE_UNAVAILABLE,
            owner,
            signed_epoch,
        );
    }
    unavailable()
}
