//! Public Agent home file browser/editor API.
//!
//! All paths are relative to `/home/` in the runtime. Authorization is
//! revalidated by the layer-2 service before each operation, so revoked shares
//! stop working immediately.
use super::transfer_budget::TransferBudget;
use crate::{AuthenticatedCaller, AuthenticatedResourceCaller, DelegatedCredential};
use axum::{
    body::{Body, HttpBody},
    extract::{MatchedPath, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use base64::Engine as _;
use cma_conversation_service::environment_service::AgentEnvironmentService;
use layer2_core::sandbox::agent_filesystem::{AgentFileError, AgentFileService, FileWriteTarget};
use layer2_core::AgentId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const MAX_AGENT_FILE_BYTES: u64 = 32 * 1024 * 1024;
const FILE_REQUEST_BYTES: usize = (MAX_AGENT_FILE_BYTES.div_ceil(3) * 4 + 4096) as usize;
const FILE_CONTENT: &str = "/api/v1/agents/{id}/files/content";
#[path = "agent_browser.rs"]
pub(crate) mod browser;
#[path = "agent_browser_control.rs"]
pub(crate) mod browser_control;
#[path = "agent_environment.rs"]
pub(crate) mod environment;
use utoipa::ToSchema;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileQuery {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    recursive: bool,
}

impl FileQuery {
    pub fn is_preview(&self) -> bool {
        const MAX_PREVIEW_BYTES: u64 = 1024 * 1024;
        matches!(self.max_bytes, Some(1..=MAX_PREVIEW_BYTES)) && !self.path.is_empty()
    }
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteFileRequest {
    path: String,
    #[serde(default)]
    expected_sha256: Option<String>,
    content_base64: String,
    #[serde(default)]
    directory: bool,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenameFileRequest {
    path: String,
    new_path: String,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct FileRenameView {
    path: String,
    new_path: String,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct FileEntryView {
    path: String,
    name: String,
    kind: String,
    size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    hidden: bool,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct FileListView {
    path: String,
    entries: Vec<FileEntryView>,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct FileReadView {
    path: String,
    size_bytes: u64,
    sha256: String,
    content_base64: String,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct FileMutationView {
    path: String,
    size_bytes: Option<u64>,
    sha256: Option<String>,
    deleted: Option<bool>,
}

pub fn agent_filesystem_router(service: Arc<AgentFileService>) -> Router {
    agent_filesystem_router_with_environment(AgentEnvironmentService::foreground(service))
}

pub fn agent_filesystem_router_with_environment(environment: Arc<AgentEnvironmentService>) -> Router {
    let service = environment.files().clone();
    Router::new()
        .route("/api/v1/agents/{id}/environment", get(environment::read).with_state(environment))
        .route(
            "/api/v1/agents/{id}/browser/control",
            get(browser_control::read)
                .post(browser_control::change)
                .layer(axum::extract::DefaultBodyLimit::max(16384)),
        )
        .route(
            "/api/v1/agents/{id}/browser",
            get(browser::read)
                .put(browser::configure)
                .delete(browser::release)
                .layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/v1/agents/{id}/files",
            post(write)
                .delete(remove)
                .layer(axum::extract::DefaultBodyLimit::max(FILE_REQUEST_BYTES)),
        )
        .route(
            "/api/v1/agents/{id}/files/rename",
            post(rename).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/api/v1/agents/{id}/files/tree", get(list))
        .route(
            FILE_CONTENT,
            get(read).layer(axum::middleware::from_fn(
                super::dependency_diagnostics::file_content,
            )),
        )
        .route("/api/v1/agents/{id}/files/download", get(download))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(FileBudget::new()),
            bounded_request,
        ))
        .layer(axum::middleware::from_fn(private_headers))
        .with_state(service)
}
struct FileBudget {
    transfers: TransferBudget,
    operations: TransferBudget,
}

impl FileBudget {
    fn new() -> Self {
        Self {
            transfers: TransferBudget::new(),
            operations: TransferBudget::new(),
        }
    }
}

async fn bounded_request(
    State(slots): State<Arc<FileBudget>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let upload =
        path == Some("/api/v1/agents/{id}/files") && request.method() == axum::http::Method::POST;
    let length = upload
        .then(|| request.body().size_hint().exact())
        .flatten()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n < FILE_REQUEST_BYTES);
    let transfer = upload
        || matches!(
            path,
            Some(FILE_CONTENT | "/api/v1/agents/{id}/files/download")
        )
        || path.is_none();
    let permit = if transfer {
        file_permit(&slots.transfers, prepared_preview(&request), length).await
    } else {
        slots.operations.operation().await.map(Some).ok_or(())
    };
    let Ok(_permit) = permit else {
        return super::problem_response(
            StatusCode::TOO_MANY_REQUESTS,
            super::problem_document(
                StatusCode::TOO_MANY_REQUESTS,
                "file_capacity",
                "File operations are busy. Retry shortly.",
                "file_capacity",
            ),
        );
    };
    let admitted = async {
        let request = if let Some(limit) = length {
            // Enforce even an incorrect body hint before JSON extraction.
            let (parts, body) = request.into_parts();
            let Ok(bytes) = axum::body::to_bytes(body, limit).await else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            axum::extract::Request::from_parts(parts, Body::from(bytes))
        } else {
            request
        };
        next.run(request).await
    };
    match tokio::time::timeout(std::time::Duration::from_secs(60), admitted).await {
        Ok(response) => response,
        Err(_) => super::problem_response(
            StatusCode::GATEWAY_TIMEOUT,
            super::problem_document(
                StatusCode::GATEWAY_TIMEOUT,
                "file_timeout",
                "File operation timed out. Refresh the file before retrying a save.",
                "file_timeout",
            ),
        ),
    }
}
fn prepared_preview(request: &axum::extract::Request) -> bool {
    matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) && request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        == Some(FILE_CONTENT)
        && request
            .extensions()
            .get::<FileQuery>()
            .is_some_and(FileQuery::is_preview)
}

async fn file_permit(
    slots: &TransferBudget,
    prepared: bool,
    length: Option<usize>,
) -> Result<Option<tokio::sync::SemaphorePermit<'_>>, ()> {
    if prepared {
        return Ok(None);
    }
    slots
        .acquire(length, FILE_REQUEST_BYTES)
        .await
        .map(Some)
        .ok_or(())
}

async fn private_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/files/tree", tag = "agents",
    params(("id" = String, Path), ("path" = Option<String>, Query)),
    responses((status = 200, body = FileListView)))]
async fn list(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, FileProblem> {
    let Query(query) = query.map_err(|_| FileProblem(AgentFileError::Invalid))?;
    let value = service
        .list(
            &caller,
            context(&resource),
            credential(&resource),
            &AgentId(id),
            &query.path,
        )
        .await?;
    Ok(super::conversation_json::json(FileListView {
        path: value.path,
        entries: value
            .entries
            .into_iter()
            .map(|e| FileEntryView {
                path: e.path,
                name: e.name,
                kind: format!("{:?}", e.kind).to_lowercase(),
                size_bytes: e.size_bytes,
                sha256: e.sha256,
                hidden: e.hidden,
            })
            .collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/files/content", tag = "agents",
    params(("id" = String, Path), ("path" = String, Query), ("max_bytes" = Option<u64>, Query)),
    responses((status = 200, body = FileReadView)))]
async fn read(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    uri: axum::http::Uri,
    prepared: Option<Extension<FileQuery>>,
) -> Result<Json<FileReadView>, FileProblem> {
    let query = match prepared {
        Some(Extension(query)) => query,
        None => {
            Query::<FileQuery>::try_from_uri(&uri)
                .map_err(|_| FileProblem(AgentFileError::Invalid))?
                .0
        }
    };
    let value = service
        .read(
            &caller,
            context(&resource),
            credential(&resource),
            &AgentId(id),
            &query.path,
            query.max_bytes.unwrap_or(MAX_AGENT_FILE_BYTES),
        )
        .await?;
    Ok(Json(FileReadView {
        path: value.path,
        size_bytes: value.size_bytes,
        sha256: value.sha256,
        content_base64: value.content_base64,
    }))
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/files/download", tag = "agents",
    params(("id" = String, Path), ("path" = String, Query)),
    responses((status = 200, body = String, content_type = "application/octet-stream")))]
async fn download(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, FileProblem> {
    let Query(query) = query.map_err(|_| FileProblem(AgentFileError::Invalid))?;
    let value = service
        .read(
            &caller,
            context(&resource),
            credential(&resource),
            &AgentId(id),
            &query.path,
            MAX_AGENT_FILE_BYTES,
        )
        .await?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.content_base64)
        .map_err(|_| FileProblem(AgentFileError::Invalid))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                download_name(&value.path, &value.sha256),
            ),
        ],
        bytes,
    )
        .into_response())
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/files", tag = "agents",
    params(("id" = String, Path)), request_body = WriteFileRequest,
    responses((status = 200, body = FileMutationView)))]
async fn write(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    target: Option<Extension<FileWriteTarget>>,
    Path(id): Path<String>,
    body: Result<Json<WriteFileRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<FileMutationView>, FileProblem> {
    let Json(body) = body.map_err(|e| {
        FileProblem(if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            AgentFileError::TooLarge
        } else {
            AgentFileError::Invalid
        })
    })?;
    let value = service
        .write(
            &caller,
            context(&resource),
            credential(&resource),
            &AgentId(id),
            &body.path,
            body.expected_sha256,
            body.content_base64,
            body.directory,
            target.as_deref(),
        )
        .await?;
    Ok(Json(FileMutationView {
        path: value.path,
        size_bytes: Some(value.size_bytes),
        sha256: Some(value.sha256),
        deleted: None,
    }))
}

#[utoipa::path(delete, path = "/api/v1/agents/{id}/files", tag = "agents",
    params(("id" = String, Path), ("path" = String, Query), ("recursive" = Option<bool>, Query)),
    responses((status = 200, body = FileMutationView)))]
async fn remove(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<FileMutationView>, FileProblem> {
    let Query(query) = query.map_err(|_| FileProblem(AgentFileError::Invalid))?;
    let value = service
        .delete(
            &caller,
            context(&resource),
            credential(&resource),
            &AgentId(id),
            &query.path,
            query.recursive,
        )
        .await?;
    Ok(Json(FileMutationView {
        path: value.path,
        size_bytes: None,
        sha256: None,
        deleted: Some(value.deleted),
    }))
}

#[utoipa::path(post, path = "/api/v1/agents/{id}/files/rename", tag = "agents",
    params(("id" = String, Path)), request_body = RenameFileRequest,
    responses((status = 200, body = FileRenameView)))]
async fn rename(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    body: Result<Json<RenameFileRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<FileRenameView>, FileProblem> {
    let Json(body) = body.map_err(|_| FileProblem(AgentFileError::Invalid))?;
    let value = cma_conversation_service::file_rename::rename(
        &service,
        &caller,
        context(&resource),
        credential(&resource),
        &AgentId(id),
        (&body.path, &body.new_path),
    )
    .await?;
    Ok(Json(FileRenameView {
        path: value.path,
        new_path: value.new_path,
    }))
}

pub(super) fn download_name(path: &str, sha256: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or("download");
    let encoded: String = name
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"file-{sha256}\"; filename*=UTF-8''{encoded}")
}
fn context(
    resource: &Option<AuthenticatedResourceCaller>,
) -> Option<&layer2_core::resource_access::CallerContext> {
    resource.as_ref().map(|r| &r.context)
}
fn credential(resource: &Option<AuthenticatedResourceCaller>) -> Option<&str> {
    resource
        .as_ref()
        .and_then(|r| r.credential.as_ref())
        .map(DelegatedCredential::value)
}

pub(super) struct FileProblem(AgentFileError);
impl From<AgentFileError> for FileProblem {
    fn from(error: AgentFileError) -> Self {
        Self(error)
    }
}
impl IntoResponse for FileProblem {
    fn into_response(self) -> Response {
        if let AgentFileError::Access(error) = self.0 {
            return super::resource_access_problem::ResourceProblem(error).into_response();
        }
        let (status, code, detail) = match self.0 {
            AgentFileError::RuntimeCapacity(capacity) => {
                return super::problems::runtime_capacity(capacity)
            }
            AgentFileError::NotFound => (
                StatusCode::NOT_FOUND,
                "file_not_found",
                "File or directory does not exist.",
            ),
            AgentFileError::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "file_too_large",
                "File exceeds the selected size limit.",
            ),
            AgentFileError::Invalid => (
                StatusCode::BAD_REQUEST,
                "invalid_file_request",
                "File path or content is invalid.",
            ),
            AgentFileError::NameTooLong => (
                StatusCode::BAD_REQUEST,
                "file_name_too_long",
                "File and folder names must be at most 255 UTF-8 bytes.",
            ),
            AgentFileError::NotReady => (
                StatusCode::CONFLICT,
                "file_runtime_not_ready",
                "The Agent runtime is not ready.",
            ),
            AgentFileError::Conflict => (
                StatusCode::CONFLICT,
                "file_conflict",
                "The file changed; refresh before saving.",
            ),
            AgentFileError::RenameDisabled => (
                StatusCode::CONFLICT,
                "file_rename_disabled",
                "File rename is not enabled.",
            ),
            AgentFileError::NameTaken => (
                StatusCode::CONFLICT,
                "file_name_taken",
                "A file or folder already has that name. Choose a different name.",
            ),
            AgentFileError::RenamePermission => (
                StatusCode::FORBIDDEN,
                "file_rename_permission",
                "This folder does not allow renaming. Choose a writable folder or ask the owner to check its permissions.",
            ),
            AgentFileError::Unsupported => (
                StatusCode::CONFLICT,
                "file_runtime_unsupported",
                "This runtime does not expose its persistent home.",
            ),
            AgentFileError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "file_unavailable",
                "Filesystem access is temporarily unavailable.",
            ),
            AgentFileError::Access(_) => unreachable!(),
        };
        super::problem_response(status, super::problem_document(status, code, detail, code))
    }
}

#[cfg(test)]
#[path = "agent_filesystem_tests.rs"]
mod tests;
