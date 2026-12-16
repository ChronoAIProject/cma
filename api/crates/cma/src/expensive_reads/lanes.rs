//! Exact read contracts select independent process-local payload budgets.
use super::{Duration, MatchedPath, Request, READ_TIMEOUT, RESPONSE_BYTES};
use axum::{
    extract::Query,
    http::{Method, Uri},
};
use layer1_public::rest::AgentFileQuery;

pub(super) const FILE_CONTENT: &str = "/api/v1/agents/{id}/files/content";

pub(super) fn small_file_read(uri: &Uri) -> Option<(AgentFileQuery, usize)> {
    let Query(query) = Query::<AgentFileQuery>::try_from_uri(uri).ok()?;
    if !query.is_preview() || !layer3_adapter::valid_agent_file_path(&query.path) {
        return None;
    }
    // JSON may escape every path byte as six characters. The fixed fields,
    // digest and size fit in 512 bytes. Charge Base64 only up to the request.
    let limit = 6 * 1024 + 512 + (query.max_bytes? as usize).div_ceil(3) * 4;
    Some((query, limit))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    Bulk,
    Conversation,
    Metadata,
    Observation,
    Report,
}

impl Lane {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Bulk => "bulk",
            Self::Conversation => "agent_conversation",
            Self::Metadata => "metadata",
            Self::Observation => "agent_observation",
            Self::Report => "report_descriptor",
        }
    }
    pub(super) fn bytes(self) -> usize {
        match self {
            Self::Bulk | Self::Conversation | Self::Metadata => RESPONSE_BYTES,
            Self::Observation => 64 * 1024,
            Self::Report => 1024 * 1024,
        }
    }
    pub(super) fn timeout(self) -> Duration {
        match self {
            Self::Report => Duration::from_secs(5),
            _ => READ_TIMEOUT,
        }
    }
    pub(super) fn retry_after(self) -> &'static str {
        match self {
            Self::Report => "2",
            _ => "1",
        }
    }
}

pub(super) fn classify(request: &Request) -> Option<Lane> {
    if !matches!(request.method(), &Method::GET | &Method::HEAD) {
        return None;
    }
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        .unwrap_or_else(|| request.uri().path());
    if matches!(
        path,
        "/api/v1/agents/{id}/events" | "/api/v1/agents/{id}/transcript"
    ) {
        return Some(Lane::Conversation);
    }
    // Usage has a fixed small response but its historical fallback still reads
    // the log. Keep admission bounded without consuming transcript capacity.
    if matches!(
        path,
        "/api/v1/agents/{id}/usage" | "/api/v1/agents/{id}/resources"
    ) {
        return Some(Lane::Observation);
    }
    // Descriptor polls never return chart series or report pages. Those have
    // larger existing contracts and must not inherit this small response cap.
    if matches!(
        path,
        "/api/v1/usage/metrics/view"
            | "/api/v1/admin/usage/metrics/view"
            | "/api/v1/usage/metrics/reports/{report}"
            | "/api/v1/admin/usage/metrics/reports/{report}"
    ) {
        return Some(Lane::Report);
    }
    if path == "/api/v1/documents"
        || (path.starts_with("/api/v1/documents/") && path != "/api/v1/documents/{id}/source")
        || matches!(
            path,
            "/api/v1/agents/{id}/artifacts"
                | "/api/v1/agents/{id}/artifacts/{artifact_id}"
                | "/api/v1/agents/{id}/files/tree"
        )
    {
        return Some(Lane::Metadata);
    }
    matches!(
        path,
        "/api/v1/account/privacy-export"
            | "/api/v1/account/privacy-export/agents/{id}/transcript"
            | "/api/v1/agents/{id}/history"
            | "/api/v1/documents/{id}/source"
            | "/api/v1/agents/{id}/artifacts/{artifact_id}/download"
            | FILE_CONTENT
            | "/api/v1/agents/{id}/files/download"
    )
    .then_some(Lane::Bulk)
}
