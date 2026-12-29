use axum::{
    http::StatusCode,
    response::{IntoResponse as _, Response},
    Json,
};
use cma_runtime_wire::runtime::GithubCredentialRoute;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub(in crate::upstream) enum Phase {
    Ingress,
    Budget,
    RequestBody,
    Prepare,
    Dns,
    Connect,
    ResponseHeaders,
    ResponseBody,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ingress => "ingress",
            Self::Budget => "budget",
            Self::RequestBody => "request_body",
            Self::Prepare => "prepare",
            Self::Dns => "dns",
            Self::Connect => "connect",
            Self::ResponseHeaders => "response_headers",
            Self::ResponseBody => "response_body",
        }
    }

    fn failure_outcome(self) -> &'static str {
        match self {
            Self::ResponseHeaders | Self::ResponseBody => "outcome_unknown",
            _ => "pre_dispatch_failure",
        }
    }
}

pub(in crate::upstream) struct WriteObservation<'a> {
    pub(super) received_at: Instant,
    connection_id: Option<&'a str>,
    generation: Option<u64>,
    pub(in crate::upstream) span: tracing::Span,
}

impl<'a> WriteObservation<'a> {
    pub(in crate::upstream) fn new(
        route: Option<&'a GithubCredentialRoute>,
        generation: Option<u64>,
        received_at: Instant,
    ) -> Self {
        let connection_id = route.map(|route| route.service_id.as_str());
        let connection_sha256 =
            connection_id.map(|id| format!("{:x}", Sha256::digest(id.as_bytes())));
        let span = tracing::debug_span!(
            "github_write",
            attempt = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed),
            connection_sha256 = connection_sha256.as_deref(),
            credential_generation = generation,
            caller_budget_known = false,
            approval_seconds = tracing::field::Empty,
        );
        Self {
            received_at,
            connection_id,
            generation,
            span,
        }
    }

    pub(super) fn elapsed_ms(&self) -> u64 {
        self.received_at.elapsed().as_millis() as u64
    }

    pub(super) fn validated_budget(&self, approval_seconds: u64) {
        self.span.record("approval_seconds", approval_seconds);
        tracing::debug!(
            elapsed_ms = self.elapsed_ms(),
            "GitHub write budget validated"
        );
    }

    pub(in crate::upstream) fn pre_dispatch_refusal(&self, phase: Phase, code: &str) {
        self.record_failure(phase, code, false, None);
    }

    pub(in crate::upstream) fn failure(
        &self,
        phase: Phase,
        status: StatusCode,
        code: &str,
        message: &str,
        retryable: bool,
        upstream_status: Option<StatusCode>,
    ) -> Response {
        self.record_failure(phase, code, retryable, upstream_status);
        (
            status,
            Json(json!({
                "code": code,
                "message": message,
                "retryable": retryable,
                "connection_id": self.connection_id,
                "credential_generation": self.generation,
                "upstream_http_status": upstream_status.map(|status| status.as_u16()),
                "service": "api-github",
            })),
        )
            .into_response()
    }

    fn record_failure(
        &self,
        phase: Phase,
        code: &str,
        retryable: bool,
        upstream_status: Option<StatusCode>,
    ) {
        tracing::debug!(
            parent: &self.span,
            outcome = phase.failure_outcome(),
            phase = phase.as_str(),
            code,
            retryable,
            elapsed_ms = self.elapsed_ms(),
            nyxid_http_status = upstream_status.map(|status| status.as_u16()),
            "GitHub write refused"
        );
    }
}
