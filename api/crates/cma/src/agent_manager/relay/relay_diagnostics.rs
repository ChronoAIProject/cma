use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use layer2_core::diagnostic_context::DiagnosticContext;
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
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
}

impl Refusal {
    const fn as_str(self) -> &'static str {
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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthorityCheck {
    FilePreviewIdentity,
    VerifiedFileOwner,
    ControlDestination,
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
    const fn as_str(self) -> &'static str {
        match self {
            Self::FilePreviewIdentity => "file_preview_identity",
            Self::VerifiedFileOwner => "verified_file_owner",
            Self::ControlDestination => "control_destination",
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

enum Surface {
    Environment,
    Skills,
    FileRead,
    FileWrite,
    PeerLive(uuid::Uuid),
}

#[derive(Clone, Copy)]
pub(super) enum RecoveryTrigger {
    PeerConnectionFailed,
    PeerOwnerHandoff,
    VerifiedWriteNotEntered,
}

impl RecoveryTrigger {
    const fn as_str(self) -> &'static str {
        match self {
            Self::PeerConnectionFailed => "peer_connection_failed",
            Self::PeerOwnerHandoff => "peer_owner_handoff",
            Self::VerifiedWriteNotEntered => "verified_write_not_entered",
        }
    }
}

pub(super) struct RelayDiagnostic {
    surface: Surface,
    request_hash: Arc<str>,
    hop_hash: Option<String>,
}

pub(super) fn peer_live_request_id(headers: &HeaderMap) -> Option<uuid::Uuid> {
    layer1_public::rest::request_id_from_headers(headers)
        .and_then(|value| uuid::Uuid::parse_str(value).ok())
        .filter(|id| id.get_version_num() == 4)
}

pub(super) fn peer_live_request_hash(request_id: uuid::Uuid) -> String {
    format!("{:x}", Sha256::digest(request_id.to_string()))
}

pub(super) fn record_peer_live_response(
    request_id: uuid::Uuid,
    side: &'static str,
    status: StatusCode,
    reason: Refusal,
) {
    // Both sides can hash the same signed request UUID without recording the
    // proof, resource identities, address, or response body.
    let authority_check = match reason {
        Refusal::AuthorityChanged(check) => Some(check.as_str()),
        _ => None,
    };
    tracing::info!(
        target: "cma::agent_manager::peer_live_admission",
        parent: None,
        request_sha256 = %peer_live_request_hash(request_id),
        side,
        http_status = status.as_u16(),
        reason = reason.as_str(),
        authority_check,
        "Agent peer live admission refused"
    );
}

pub(super) fn peer_live_refusal(
    diagnostic: Option<&RelayDiagnostic>,
    reason: Refusal,
    response: Response,
) -> Response {
    if let Some(RelayDiagnostic {
        surface: Surface::PeerLive(id),
        ..
    }) = diagnostic
    {
        record_peer_live_response(*id, "owner", response.status(), reason);
    }
    response
}

pub(super) fn peer_live_forbidden(
    diagnostic: Option<&RelayDiagnostic>,
    reason: Refusal,
) -> Response {
    peer_live_refusal(diagnostic, reason, StatusCode::FORBIDDEN.into_response())
}

pub(super) fn peer_write_entered(request: &Request, epoch: u64) {
    if request
        .extensions()
        .get::<super::http::VerifiedPeer>()
        .is_none()
    {
        return;
    }
    let operation = match (request.method().as_str(), request.uri().path()) {
        ("PATCH", path) if path.starts_with("/api/v1/agents/") => match path.rsplit('/').next() {
            Some("preferences") => "preferences",
            Some("settings") => "settings",
            _ => return,
        },
        ("POST", path) if path.starts_with("/api/v1/agents/") && path.ends_with("/skills") => {
            "skill_install"
        }
        ("POST", path) if path.starts_with("/api/v2/agents/") && path.ends_with("/controls") => {
            "response_control"
        }
        _ => return,
    };
    let Some(request_id) = layer1_public::rest::request_id_from_headers(request.headers()) else {
        return;
    };
    // A random request UUID can be correlated across the trusted relay hop
    // without exposing client-provided identifiers, resource IDs or payloads.
    if !uuid::Uuid::parse_str(request_id).is_ok_and(|id| id.get_version_num() == 4) {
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
    pub(super) fn peer_live_id(&self) -> Option<uuid::Uuid> {
        match self.surface {
            Surface::PeerLive(id) => Some(id),
            _ => None,
        }
    }

    pub(super) fn from_request(request: &Request) -> Option<Self> {
        let (method, path) = (request.method(), request.uri().path());
        let surface =
            if method == Method::GET && path.starts_with("/internal/agent-manager/v1/live/") {
                Surface::PeerLive(peer_live_request_id(request.headers())?)
            } else {
                let (_, suffix) = path.strip_prefix("/api/v1/agents/")?.split_once('/')?;
                match (method, suffix) {
                    (&Method::GET, "environment") => Surface::Environment,
                    (&Method::GET | &Method::HEAD, "skills") => Surface::Skills,
                    (&Method::POST, "files") => Surface::FileWrite,
                    _ if super::file_read::eligible(path, method) => Surface::FileRead,
                    _ => return None,
                }
            };
        Some(Self {
            surface,
            request_hash: DiagnosticContext::current().request_hash,
            hop_hash: None,
        })
    }

    /// The per-process request hashes differ. The authenticated hop is a
    /// shared correlation input. Never record the hop proof itself.
    pub(super) fn correlate_hop(&mut self, proof: &[u8]) {
        if !matches!(self.surface, Surface::PeerLive(_)) {
            self.hop_hash = Some(format!("{:x}", Sha256::digest(proof)));
        }
    }

    pub(super) fn record(&self, reason: Refusal) {
        self.record_status(reason, StatusCode::SERVICE_UNAVAILABLE);
    }

    pub(super) fn record_skills_authorization_unavailable(&self) {
        if matches!(self.surface, Surface::Skills) {
            self.record(Refusal::AuthorizationUnavailable);
        }
    }

    pub(super) fn record_status(&self, reason: Refusal, status: StatusCode) {
        if let Surface::PeerLive(id) = self.surface {
            record_peer_live_response(id, "owner", status, reason);
        } else if matches!(self.surface, Surface::Environment) {
            tracing::info!(
                target: "cma::agent_manager::environment_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                reason = reason.as_str(),
                "Agent Environment relay refused"
            );
        } else if matches!(self.surface, Surface::Skills) {
            if status != StatusCode::SERVICE_UNAVAILABLE {
                return;
            }
            tracing::info!(
                target: "cma::agent_manager::skills_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                http_status = status.as_u16(),
                reason = reason.as_str(),
                authority_check = match reason {
                    Refusal::AuthorityChanged(check) => Some(check.as_str()),
                    _ => None,
                },
                "Agent skills relay refused"
            );
        } else {
            tracing::info!(
                target: "cma::agent_manager::file_relay",
                parent: None,
                request_hash = self.request_hash.as_ref(),
                hop_hash = self.hop_hash.as_deref(),
                operation = if matches!(self.surface, Surface::FileRead) { "read" } else { "write" },
                reason = reason.as_str(),
                "Agent file relay refused"
            );
        }
    }

    pub(super) fn recovery(&self, trigger: RecoveryTrigger, status: Option<StatusCode>) {
        let outcome = match status {
            None => "started",
            Some(status) if status.is_success() => "recovered",
            Some(_) => "refused",
        };
        tracing::info!(
            target: "cma::agent_manager::file_relay",
            parent: None,
            request_hash = self.request_hash.as_ref(),
            hop_hash = self.hop_hash.as_deref(),
            operation = if matches!(self.surface, Surface::FileRead) { "read" } else { "write" },
            trigger = trigger.as_str(),
            outcome,
            status = status.map(|status| status.as_u16()),
            "Agent file relay handoff recovery"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_manager::relay::public_access::{
        fixture::{auth, context, fixture, router_with_policy},
        PublicAuthorization, PublicRefusal, PublicRequest,
    };
    use layer2_core::sandbox::agent_filesystem::FileWriteTarget;
    use std::{
        io::Write,
        sync::{atomic::Ordering, Mutex},
    };
    use tower::ServiceExt as _;
    use tracing::instrument::WithSubscriber as _;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Log {
        fn dispatch(&self) -> tracing::Dispatch {
            let output = self.clone();
            tracing::Dispatch::new(
                tracing_subscriber::fmt()
                    .json()
                    .with_current_span(false)
                    .with_span_list(false)
                    .without_time()
                    .with_writer(move || output.clone())
                    .finish(),
            )
        }

        fn skills_events(&self) -> Vec<serde_json::Value> {
            serde_json::Deserializer::from_slice(&self.0.lock().unwrap())
                .into_iter::<serde_json::Value>()
                .map(Result::unwrap)
                .filter(|event| event["target"] == "cma::agent_manager::skills_relay")
                .collect()
        }
    }

    #[test]
    fn skills_refusal_logs_opaque_correlation_and_typed_reason() {
        let log = Log::default();
        let request = Request::builder()
            .method(Method::HEAD)
            .uri("/api/v1/agents/agt-sensitive/skills")
            .body(axum::body::Body::empty())
            .unwrap();

        tracing::dispatcher::with_default(&log.dispatch(), || {
            let context = DiagnosticContext {
                route: "GET /api/v1/agents/{id}/skills".into(),
                request_hash: "opaque-request-hash".into(),
                worker: "request",
                phase: "request",
            };
            context.sync_scope(|| {
                let mut diagnostic = RelayDiagnostic::from_request(&request).unwrap();
                diagnostic.correlate_hop(b"synthetic-hop");
                diagnostic.record(Refusal::OwnerMissing);
                diagnostic.record(Refusal::AuthorityChanged(AuthorityCheck::SignedOwnerToken));
                diagnostic.record_status(Refusal::PeerResponse, StatusCode::NOT_FOUND);
            });
        });

        let records = log.skills_events();
        assert_eq!(records.len(), 2);
        for event in &records {
            assert_eq!(event["target"], "cma::agent_manager::skills_relay");
            assert_eq!(event["fields"]["http_status"], 503);
            assert_eq!(event["fields"]["request_hash"], "opaque-request-hash");
            assert_eq!(event["fields"]["hop_hash"].as_str().unwrap().len(), 64);
        }
        assert_eq!(records[0]["fields"]["reason"], "owner_missing");
        assert!(records[0]["fields"].get("authority_check").is_none());
        assert_eq!(records[1]["fields"]["reason"], "authority_changed");
        assert_eq!(
            records[1]["fields"]["authority_check"],
            "signed_owner_token"
        );
        let serialized = serde_json::to_string(&records).unwrap();
        assert!(!serialized.contains("agt-sensitive"));
        assert!(!serialized.contains("synthetic-hop"));
    }

    struct RefusingAuthorizer(StatusCode);

    #[async_trait::async_trait]
    impl PublicAuthorization for RefusingAuthorizer {
        async fn authorize(
            &self,
            request: PublicRequest<'_>,
        ) -> Result<Option<FileWriteTarget>, PublicRefusal> {
            assert_eq!(request.method, Method::GET);
            assert!(request.uri.path().ends_with("/skills"));
            Err(self.0.into())
        }
    }

    #[tokio::test]
    async fn routed_skills_authorization_logs_only_the_service_unavailable_refusal() {
        let f = fixture(auth("owner"), "agt-public", "owner").await;
        let log = Log::default();
        for (status, problem, correlation) in [
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "resource_access_unavailable",
                "opaque-unavailable-request",
            ),
            (
                StatusCode::FORBIDDEN,
                "resource_forbidden",
                "opaque-forbidden-request",
            ),
        ] {
            let (router, ownership) =
                router_with_policy(&f, Arc::new(RefusingAuthorizer(status))).await;
            let caller = context("owner");
            let request = Request::builder()
                .method(Method::GET)
                .uri("/api/v1/agents/agt-public/skills")
                .extension(layer1_public::AuthenticatedSubject(
                    caller.caller.subject.clone(),
                ))
                .extension(caller)
                .body(axum::body::Body::empty())
                .unwrap();
            let response = DiagnosticContext {
                route: "GET /api/v1/agents/{id}/skills".into(),
                request_hash: correlation.into(),
                worker: "request",
                phase: "request",
            }
            .scope(router.oneshot(request).with_subscriber(log.dispatch()))
            .await
            .unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(
                response.headers()["content-type"],
                "application/problem+json"
            );
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], problem);
            assert_eq!(body["status"], status.as_u16());
            assert_eq!(ownership.calls.load(Ordering::SeqCst), 0);
        }

        let records = log.skills_events();
        assert_eq!(records.len(), 1);
        let fields = &records[0]["fields"];
        assert_eq!(fields["http_status"], 503);
        assert_eq!(fields["reason"], "authorization_unavailable");
        assert_eq!(fields["request_hash"], "opaque-unavailable-request");
        assert!(!records[0].to_string().contains("agt-public"));
    }
}
