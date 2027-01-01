//! Relay diagnostics with opaque request and hop correlation.

use crate::relay_diagnostic_policy::{
    diagnostic_authorization, diagnostic_file_label, diagnostic_live_id, diagnostic_peer_surface,
    diagnostic_request_version, internal_diagnostic_surface, public_diagnostic_surface,
    relay_diagnostic_target, relay_recovery_outcome, DiagnosticSurface, InternalDiagnostic,
};
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_diagnostics_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    AdmissionClosed,
    CoordinatorNotReady,
    AuthorizationUnavailable,
    MembershipUnavailable,
    OwnerLookupUnavailable,
    OwnerMissing,
    OwnerMemberUnavailable,
    AuthorityChanged(AuthorityCheck),
    PeerSignature,
    PeerTransport,
    PeerResponse,
    HandoffRecoveryDeadline,
    ObserverSlotsExhausted,
    BodyBudgetExhausted,
    BodyTooLarge,
    InvalidAgent,
    PeerProofMissing,
    OwnerNotLocal,
    ExecutionAuthorityMissing,
    LiveUpdatesUnavailable,
    ControlTransportMissing,
    ControlBindingUnavailable,
    ControlExchangeFailed,
    ControlExchangeDeadline,
}

impl Refusal {
    // Rule — Only a changed authority carries its exact authority check label.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_refusal_authority_rule(self, label)))]
    pub fn authority_check(self) -> Option<&'static str> {
        match self {
            Self::AuthorityChanged(check) => Some(check.as_str()),
            _ => None,
        }
    }

    // Rule — Each typed refusal has one established diagnostic label.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_refusal_label_rule(self, label)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdmissionClosed => "admission_closed",
            Self::CoordinatorNotReady => "coordinator_not_ready",
            Self::AuthorizationUnavailable => "authorization_unavailable",
            Self::MembershipUnavailable => "membership_unavailable",
            Self::OwnerLookupUnavailable => "owner_lookup_unavailable",
            Self::OwnerMissing => "owner_missing",
            Self::OwnerMemberUnavailable => "owner_member_unavailable",
            Self::AuthorityChanged(_) => "authority_changed",
            Self::PeerSignature => "peer_signature",
            Self::PeerTransport => "peer_transport",
            Self::PeerResponse => "peer_response",
            Self::HandoffRecoveryDeadline => "handoff_recovery_deadline",
            Self::ObserverSlotsExhausted => "observer_slots_exhausted",
            Self::BodyBudgetExhausted => "body_budget_exhausted",
            Self::BodyTooLarge => "body_too_large",
            Self::InvalidAgent => "invalid_agent",
            Self::PeerProofMissing => "peer_proof_missing",
            Self::OwnerNotLocal => "owner_not_local",
            Self::ExecutionAuthorityMissing => "execution_authority_missing",
            Self::LiveUpdatesUnavailable => "live_updates_unavailable",
            Self::ControlTransportMissing => "control_transport_missing",
            Self::ControlBindingUnavailable => "control_binding_unavailable",
            Self::ControlExchangeFailed => "control_exchange_failed",
            Self::ControlExchangeDeadline => "control_exchange_deadline",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityCheck {
    FilePreviewIdentity,
    VerifiedFileOwner,
    ControlDestination,
    ControlLineage,
    SignedReceiver,
    LeaseDeadline,
    LocalAcquireError,
    LocalAuthorityUnavailable,
    ResolvedAuthorityCurrent,
    ResolvedOwnerToken,
    SignedOwnerToken,
    ExecutionGuard,
    ExecutionAgent,
}

impl AuthorityCheck {
    // Rule — Each typed authority check has its own established diagnostic label.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_authority_label_rule(self, label)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FilePreviewIdentity => "file_preview_identity",
            Self::VerifiedFileOwner => "verified_file_owner",
            Self::ControlDestination => "control_destination",
            Self::ControlLineage => "control_lineage",
            Self::SignedReceiver => "signed_receiver",
            Self::LeaseDeadline => "lease_deadline",
            Self::LocalAcquireError => "local_acquire_error",
            Self::LocalAuthorityUnavailable => "local_authority_unavailable",
            Self::ResolvedAuthorityCurrent => "resolved_authority_current",
            Self::ResolvedOwnerToken => "resolved_owner_token",
            Self::SignedOwnerToken => "signed_owner_token",
            Self::ExecutionGuard => "execution_guard",
            Self::ExecutionAgent => "execution_agent",
        }
    }
}

pub type Surface = DiagnosticSurface<uuid::Uuid>;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecoveryTrigger {
    PeerConnectionFailed,
    PeerOwnerHandoff,
    VerifiedWriteNotEntered,
}

impl RecoveryTrigger {
    // Rule — Every recovery trigger has its own established diagnostic label.
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_recovery_trigger_rule(self, label)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PeerConnectionFailed => "peer_connection_failed",
            Self::PeerOwnerHandoff => "peer_owner_handoff",
            Self::VerifiedWriteNotEntered => "verified_write_not_entered",
        }
    }
}

pub struct RelayDiagnostic {
    surface: Surface,
    request_hash: Arc<str>,
    hop_hash: Option<String>,
}

// formal: core — Use the caller's unambiguous request identifier and keep the exact parsed version 4 UUID. | relay_diagnostic_policy::diagnostic_request_version
pub fn parse_peer_live_request_id(value: &str) -> Option<uuid::Uuid> {
    uuid::Uuid::parse_str(value)
        .ok()
        .filter(|id| diagnostic_request_version(id.get_version_num()))
}

// formal: no decision — Hash the canonical UUID text using the original digest format.
pub fn peer_live_request_hash(request_id: uuid::Uuid) -> String {
    format!("{:x}", Sha256::digest(request_id.to_string()))
}

// formal: core — Emit the original peer diagnostic with its checked refusal label and opaque request hash. | relay_diagnostics::Refusal::as_str
pub fn record_peer_live_response(
    request_id: uuid::Uuid,
    side: &'static str,
    status: StatusCode,
    reason: Refusal,
) {
    // Both sides can hash the same signed request UUID without recording the
    // proof, resource identities, address, or response body.
    tracing::info!(
        target: "cma::agent_manager::peer_live_admission",
        parent: None,
        request_sha256 = %peer_live_request_hash(request_id),
        side,
        http_status = status.as_u16(),
        reason = reason.as_str(),
        authority_check = reason.authority_check(),
        "Agent peer live admission refused"
    );
}

// formal: core — Record the original refusal only on the checked peer diagnostic surfaces. | relay_diagnostic_policy::diagnostic_peer_surface
pub fn peer_live_refusal(
    diagnostic: Option<&RelayDiagnostic>,
    reason: Refusal,
    response: Response,
) -> Response {
    if let Some(diagnostic) = diagnostic.filter(|d| diagnostic_peer_surface(d.surface)) {
        diagnostic.record_status(reason, response.status());
    }
    response
}

// formal: core — Supply the fixed forbidden response to the existing peer diagnostic path. | relay_diagnostic_policy::diagnostic_peer_surface
pub fn peer_live_forbidden(diagnostic: Option<&RelayDiagnostic>, reason: Refusal) -> Response {
    peer_live_refusal(diagnostic, reason, StatusCode::FORBIDDEN.into_response())
}

// formal: no decision — Emit the original peer write event using the supplied qualified operation and opaque request hash.
pub fn record_peer_write(operation: &'static str, request_id: &str, epoch: u64) {
    // A random request UUID can be correlated across the trusted relay hop
    // without exposing client-provided identifiers, resource IDs or payloads.
    if !uuid::Uuid::parse_str(request_id)
        .is_ok_and(|id| diagnostic_request_version(id.get_version_num()))
    {
        return;
    }
    tracing::debug!(
        target: "cma::agent_manager::peer_write",
        parent: None,
        request_sha256 = %format!("{:x}", Sha256::digest(request_id)),
        operation,
        epoch,
        "verified peer write entered owner scope"
    );
}

impl RelayDiagnostic {
    // formal: no decision — Keep the supplied surface and request hash with no hop hash yet.
    pub fn new(surface: Surface, request_hash: Arc<str>) -> Self {
        Self {
            surface,
            request_hash,
            hop_hash: None,
        }
    }

    // formal: no decision — Borrow the existing opaque hop hash.
    pub fn hop_hash(&self) -> Option<&str> {
        self.hop_hash.as_deref()
    }

    // formal: core — Keep the exact identifier on the peer-live surface. | relay_diagnostic_policy::diagnostic_live_id
    pub fn peer_live_id(&self) -> Option<uuid::Uuid> {
        diagnostic_live_id(self.surface)
    }

    // formal: core — Use the original method and path and read the qualified request ID only on the live peer route. | relay_diagnostic_policy::internal_diagnostic_surface
    pub fn from_request(
        request: &Request,
        peer_live_request_id: impl FnOnce(&HeaderMap) -> Option<uuid::Uuid>,
        request_hash: impl FnOnce() -> Arc<str>,
    ) -> Option<Self> {
        let (method, path) = (request.method(), request.uri().path());
        let surface = match internal_diagnostic_surface(method.as_str(), path.as_bytes()) {
            Some(InternalDiagnostic::Live) => {
                Surface::PeerLive(peer_live_request_id(request.headers())?)
            }
            Some(InternalDiagnostic::Control) => Surface::PeerControl,
            None => {
                let operation = path
                    .strip_prefix("/api/v1/agents/")
                    .and_then(|rest| rest.split_once('/'))
                    .map(|(_, suffix)| suffix);
                public_diagnostic_surface(method.as_str(), operation)?
            }
        };
        Some(Self::new(surface, request_hash()))
    }

    /// The per-process request hashes differ. The authenticated hop is a
    /// shared correlation input. Never record the hop proof itself.
    // formal: core — Only an ordinary diagnostic records the opaque hash of the supplied proof. | relay_diagnostic_policy::diagnostic_peer_surface
    pub fn correlate_hop(&mut self, proof: &[u8]) {
        if !diagnostic_peer_surface(self.surface) {
            self.hop_hash = Some(format!("{:x}", Sha256::digest(proof)));
        }
    }

    // formal: core — Use the established unavailable status for this refusal. | relay_diagnostic_policy::relay_diagnostic_target
    pub fn record(&self, reason: Refusal) {
        self.record_status(reason, StatusCode::SERVICE_UNAVAILABLE);
    }

    // formal: core — Read the retained refusal only on the qualified unavailable control response. | relay_diagnostic_policy::relay_diagnostic_target
    pub fn record_control_response(&self, response: &Response) {
        if matches!(
            relay_diagnostic_target(self.surface, response.status().as_u16()),
            Some(Surface::PeerControl)
        ) {
            if let Some(reason) = response.extensions().get::<Refusal>() {
                self.record(*reason);
            }
        }
    }

    // formal: core — Emit the fixed refusal only on the checked diagnostic surfaces. | relay_diagnostic_policy::diagnostic_authorization
    pub fn record_authorization_unavailable(&self) {
        if diagnostic_authorization(self.surface) {
            self.record(Refusal::AuthorizationUnavailable);
        }
    }

    // formal: core — Emit exactly the log selected for the original surface and status. | relay_diagnostic_policy::relay_diagnostic_target
    pub fn record_status(&self, reason: Refusal, status: StatusCode) {
        match relay_diagnostic_target(self.surface, status.as_u16()) {
            None => {}
            Some(Surface::PeerLive(id)) => record_peer_live_response(id, "owner", status, reason),
            Some(Surface::PeerControl) => tracing::info!(
                target: "cma::agent_manager::control_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                http_status = status.as_u16(),
                reason = reason.as_str(),
                authority_check = reason.authority_check(),
                "Agent control relay unavailable"
            ),
            Some(Surface::Environment) => tracing::info!(
                target: "cma::agent_manager::environment_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                reason = reason.as_str(),
                "Agent Environment relay refused"
            ),
            Some(Surface::Settings) => tracing::info!(
                target: "cma::agent_manager::settings_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                reason = reason.as_str(),
                authority_check = reason.authority_check(),
                "Agent settings relay unavailable"
            ),
            Some(Surface::Skills) => tracing::info!(
                target: "cma::agent_manager::skills_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                http_status = status.as_u16(),
                reason = reason.as_str(),
                authority_check = reason.authority_check(),
                "Agent skills relay refused"
            ),
            Some(Surface::FileRead | Surface::FileWrite) => tracing::info!(
                target: "cma::agent_manager::file_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                operation = diagnostic_file_label(self.surface),
                reason = reason.as_str(),
                authority_check = reason.authority_check(),
                "Agent file relay refused"
            ),
        }
    }

    // formal: core — Keep the actual status and record its checked recovery outcome. | relay_diagnostic_policy::relay_recovery_outcome
    pub fn recovery(&self, trigger: RecoveryTrigger, status: Option<StatusCode>) {
        let outcome = relay_recovery_outcome(status.map(|status| status.as_u16()));
        tracing::info!(
            target: "cma::agent_manager::file_relay",
            parent: None,
            request_hash = self.request_hash.as_ref(),
            hop_hash = self.hop_hash.as_deref(),
            operation = diagnostic_file_label(self.surface),
            trigger = trigger.as_str(),
            outcome,
            status = status.map(|status| status.as_u16()),
            "Agent file relay handoff recovery"
        );
    }
}
