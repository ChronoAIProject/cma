use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use layer2_core::{
    sandbox::{
        privacy_export::{PrivacyExport, PrivacyExportError},
        AgentReadError, AgentTranscriptPageRequest,
    },
    AgentId,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::account_deletion::AccountReader;
use crate::{
    release_rules::{
        export_cursor_allowed, export_query, export_transcript_request, ExportAdmissionError,
    },
    AuthenticatedCaller,
};
#[cfg(test)]
use {axum::Extension, layer2_core::account_deletion::OwnerSessionAuthority};

mod package;
#[cfg(test)]
pub(in crate::rest) mod tests;

const DEADLINE: Duration = Duration::from_secs(15);

pub fn router(service: Arc<PrivacyExport>) -> Router {
    Router::new()
        .route("/api/v1/account/privacy-export", get(inventory))
        .route(
            "/api/v1/account/privacy-export/agents/{id}/transcript",
            get(transcript),
        )
        .with_state(service)
        .layer(axum::middleware::map_response(private_response))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct InventoryQuery {
    cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct Entry<'a> {
    id: &'a str,
    title: Option<&'a str>,
}

#[derive(Serialize, ToSchema)]
struct Inventory<'a> {
    owner_subject: &'a str,
    data_class: &'static str,
    agents: Vec<Entry<'a>>,
    next: Option<&'a str>,
}

#[utoipa::path(get, path = "/api/v1/account/privacy-export", tag = "privacy export",
    params(("cursor" = Option<String>, Query)),
    responses((status = 200, body = Inventory), (status = 400), (status = 401),
        (status = 403), (status = 404), (status = 409), (status = 503)))]
// formal: core — Check export authority and cursor before querying the domain service; encode and finish before releasing the data. | release_rules::export_query
async fn inventory(
    State(service): State<Arc<PrivacyExport>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    AccountReader(authority): AccountReader,
    query: Result<Query<InventoryQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Problem> {
    let (authority, Query(query)) = match export_query(authority.as_ref(), query) {
        Ok(inputs) => inputs,
        Err(ExportAdmissionError::OwnerSessionRequired) => {
            return Err(PrivacyExportError::OwnerSessionRequired.into())
        }
        Err(ExportAdmissionError::InvalidQuery) => return Err(Problem::Invalid),
    };
    if !export_cursor_allowed(query.cursor.as_deref().map(str::as_bytes)) {
        return Err(Problem::Invalid);
    }
    within_deadline(async {
        let inventory = service
            .inventory(&caller, Some(authority), query.cursor)
            .await?;
        let body = encode(&Inventory {
            owner_subject: caller.subject.as_str(),
            data_class: "retained_conversation",
            agents: inventory
                .agents
                .items
                .iter()
                .map(|agent| Entry {
                    id: agent.id.as_str(),
                    title: agent.title.as_deref(),
                })
                .collect(),
            next: inventory.agents.next.as_deref(),
        })?;
        service.finish_inventory(&caller, inventory).await?;
        Ok(json_response(body))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct TranscriptQuery {
    agent: Option<String>,
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
    limit: Option<u16>,
}

#[utoipa::path(get, path = "/api/v1/account/privacy-export/agents/{id}/transcript", tag = "privacy export",
    params(("id" = String, Path), ("agent" = Option<String>, Query), ("turn" = Option<u64>, Query),
        ("after" = Option<u64>, Query), ("through" = Option<u64>, Query),
        ("limit" = Option<u16>, Query, description = "Source entries per page, 1–32")),
    responses((status = 200, body = package::TranscriptPackage), (status = 400), (status = 401),
        (status = 403), (status = 404), (status = 409), (status = 413), (status = 503)))]
// formal: core — Require personal authority then a complete bound request, call the domain export, and finish the transcript before returning it. | release_rules::export_query
async fn transcript(
    State(service): State<Arc<PrivacyExport>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    AccountReader(authority): AccountReader,
    Path(id): Path<String>,
    query: Result<Query<TranscriptQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Problem> {
    let (authority, Query(query)) = match export_query(authority.as_ref(), query) {
        Ok(inputs) => inputs,
        Err(ExportAdmissionError::OwnerSessionRequired) => {
            return Err(PrivacyExportError::OwnerSessionRequired.into())
        }
        Err(ExportAdmissionError::InvalidQuery) => return Err(Problem::Invalid),
    };
    let window = export_transcript_request(
        &id,
        query.agent.as_deref(),
        query.turn,
        query.after,
        query.through,
        query.limit,
    )
    .ok_or(Problem::Invalid)?;
    let request = AgentTranscriptPageRequest {
        turn: window.turn,
        after: window.after,
        through: window.through,
        limit: window.limit,
    };
    within_deadline(async {
        let reading = service
            .transcript(&caller, Some(authority), &AgentId(id), &request)
            .await?;
        let package =
            package::transcript_package(caller.subject.as_str(), &request, &reading.page)?;
        let body = encode(&package)?;
        service.finish_transcript(&caller, reading).await?;
        tracing::debug!(
            bytes = package.manifest.size_bytes,
            "Privacy export page prepared"
        );
        Ok(json_response(body))
    })
    .await
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, Problem> {
    serde_json::to_vec(value).map_err(|_| Problem::Unavailable)
}

fn json_response(body: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

async fn within_deadline(
    operation: impl std::future::Future<Output = Result<Response, Problem>>,
) -> Result<Response, Problem> {
    tokio::time::timeout(DEADLINE, operation)
        .await
        .map_err(|_| Problem::Unavailable)?
}

async fn private_response(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

enum Problem {
    Domain(PrivacyExportError),
    Invalid,
    Unavailable,
    TooLarge,
}

impl From<PrivacyExportError> for Problem {
    fn from(error: PrivacyExportError) -> Self {
        Self::Domain(error)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        use PrivacyExportError::*;
        let (status, code, detail) = match self {
            Self::Invalid | Self::Domain(Read(AgentReadError::InvalidPage)) => (
                StatusCode::BAD_REQUEST,
                "privacy_export_invalid_page",
                "The export page is invalid.",
            ),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "privacy_export_page_too_large",
                "The export page exceeds its delivery limit. Try a smaller page.",
            ),
            Self::Domain(OwnerSessionRequired) => (
                StatusCode::FORBIDDEN,
                "privacy_export_owner_session_required",
                "Sign in as the personal owner to export account data.",
            ),
            Self::Domain(Erasing) => (
                StatusCode::FORBIDDEN,
                "account_deletion_in_progress",
                "Account deletion is in progress.",
            ),
            Self::Domain(SourceChanged) => (
                StatusCode::CONFLICT,
                "privacy_export_source_changed",
                "The export source changed. Start a fresh export.",
            ),
            Self::Domain(SourceUnavailable) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "privacy_export_source_unavailable",
                "This history cannot currently be exported within the source limits.",
            ),
            Self::Domain(Read(error)) => {
                return super::instance_problem::InstanceProblem::from(error).into_response()
            }
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "privacy_export_unavailable",
                "The export could not be prepared.",
            ),
        };
        tracing::debug!(code, "Privacy export request refused");
        super::problem_response(
            status,
            super::problem_document(status, "privacy-export", detail, code),
        )
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(inventory, transcript))]
struct PrivacyExportApi;

pub(crate) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;
    PrivacyExportApi::openapi()
}
