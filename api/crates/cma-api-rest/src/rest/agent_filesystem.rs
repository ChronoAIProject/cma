//! Public Agent home file browser/editor API.
//!
//! All paths are relative to `/home/` in the runtime. Authorization is
//! revalidated by the layer-2 service before each operation, so revoked shares
//! stop working immediately.
use super::transfer_budget::TransferBudget;
use crate::agent_file_rules::{
    file_basename_start, file_download_byte, file_failure, file_observation, file_permit_result,
    file_prepared_preview, file_preview, file_query_plan, file_resource, file_route, file_transfer,
    file_upload_length, file_write_input, DownloadByte, FileFailure, FileInputError, FileQueryPlan,
    FileReply, FileRoute, FileTransfer,
};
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
    // formal: core — Check the actual preview path and size. | agent_file_rules::file_preview
    pub fn is_preview(&self) -> bool {
        file_preview(&self.path, self.max_bytes)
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
    Router::new()
        .route("/api/v1/agents/{id}/environment", get(environment::read))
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

// formal: core — Select the exact route budget and preserve upload hint admission. | agent_file_rules::file_route
async fn bounded_request(
    State(slots): State<Arc<FileBudget>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let route = file_route(path, request.method().as_str());
    let length = if matches!(route, FileRoute::Upload) {
        file_upload_length(request.body().size_hint().exact(), FILE_REQUEST_BYTES)
    } else {
        None
    };
    let permit = match route {
        FileRoute::Upload | FileRoute::Transfer => {
            file_permit(&slots.transfers, prepared_preview(&request), length).await
        }
        FileRoute::Operation => file_permit_result(slots.operations.operation().await),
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
            let Ok(bytes) = file_observation(axum::body::to_bytes(body, limit).await, ()) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            axum::extract::Request::from_parts(parts, Body::from(bytes))
        } else {
            request
        };
        next.run(request).await
    };
    match file_observation(
        tokio::time::timeout(std::time::Duration::from_secs(60), admitted).await,
        (),
    ) {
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
// formal: core — Use the mounted content path, actual method and exact prepared query. | agent_file_rules::file_prepared_preview
fn prepared_preview(request: &axum::extract::Request) -> bool {
    file_prepared_preview(
        request
            .extensions()
            .get::<MatchedPath>()
            .map(MatchedPath::as_str),
        request.method().as_str(),
        request
            .extensions()
            .get::<FileQuery>()
            .map(|query| (query.path.as_str(), query.max_bytes)),
    )
}

// formal: core — Keep a prepared preview permit or acquire the exact transfer charge. | agent_file_rules::file_transfer
async fn file_permit(
    slots: &TransferBudget,
    prepared: bool,
    length: Option<usize>,
) -> Result<Option<tokio::sync::SemaphorePermit<'_>>, ()> {
    match file_transfer(prepared, length) {
        FileTransfer::AlreadyPrepared => Ok(None),
        FileTransfer::Acquire(length) => {
            file_permit_result(slots.acquire(length, FILE_REQUEST_BYTES).await)
        }
    }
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
// formal: core — Preserve the exact decoded input before the authorized service call. | agent_file_rules::file_observation
async fn list(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, FileProblem> {
    let Query(query) = file_observation(query, FileProblem(AgentFileError::Invalid))?;
    let (context, credential) = resource_parts(&resource);
    let value = service
        .list(&caller, context, credential, &AgentId(id), &query.path)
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
// formal: core — Preserve the exact prepared query before URI decoding. | agent_file_rules::file_query_plan
async fn read(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    uri: axum::http::Uri,
    prepared: Option<Extension<FileQuery>>,
) -> Result<Json<FileReadView>, FileProblem> {
    let query = match file_query_plan(prepared) {
        FileQueryPlan::Prepared(Extension(query)) => query,
        FileQueryPlan::DecodeUri => {
            file_observation(
                Query::<FileQuery>::try_from_uri(&uri),
                FileProblem(AgentFileError::Invalid),
            )?
            .0
        }
    };
    let (context, credential) = resource_parts(&resource);
    let value = service
        .read(
            &caller,
            context,
            credential,
            &AgentId(id),
            &query.path,
            crate::page_limit(query.max_bytes, MAX_AGENT_FILE_BYTES),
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
// formal: core — Preserve the exact decoded input before the authorized service call. | agent_file_rules::file_observation
async fn download(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, FileProblem> {
    let Query(query) = file_observation(query, FileProblem(AgentFileError::Invalid))?;
    let (context, credential) = resource_parts(&resource);
    let value = service
        .read(
            &caller,
            context,
            credential,
            &AgentId(id),
            &query.path,
            MAX_AGENT_FILE_BYTES,
        )
        .await?;
    let bytes = file_observation(
        base64::engine::general_purpose::STANDARD.decode(value.content_base64),
        FileProblem(AgentFileError::Invalid),
    )?;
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
// formal: core — Preserve the decoded write body or exact oversized refusal. | agent_file_rules::file_write_input
async fn write(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    target: Option<Extension<FileWriteTarget>>,
    Path(id): Path<String>,
    body: Result<Json<WriteFileRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<FileMutationView>, FileProblem> {
    let Json(body) =
        file_write_input(body.map_err(|error| error.status().as_u16())).map_err(|error| {
            FileProblem(match error {
                FileInputError::TooLarge => AgentFileError::TooLarge,
                FileInputError::Invalid => AgentFileError::Invalid,
            })
        })?;
    let (context, credential) = resource_parts(&resource);
    let value = service
        .write(
            &caller,
            context,
            credential,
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
// formal: core — Preserve the exact decoded input before the authorized service call. | agent_file_rules::file_observation
async fn remove(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    query: Result<Query<FileQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<FileMutationView>, FileProblem> {
    let Query(query) = file_observation(query, FileProblem(AgentFileError::Invalid))?;
    let (context, credential) = resource_parts(&resource);
    let value = service
        .delete(
            &caller,
            context,
            credential,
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
// formal: core — Preserve the exact decoded input before the authorized service call. | agent_file_rules::file_observation
async fn rename(
    State(service): State<Arc<AgentFileService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    body: Result<Json<RenameFileRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<FileRenameView>, FileProblem> {
    let Json(body) = file_observation(body, FileProblem(AgentFileError::Invalid))?;
    let (context, credential) = resource_parts(&resource);
    let value = service
        .rename(
            &caller,
            context,
            credential,
            &AgentId(id),
            (&body.path, &body.new_path),
        )
        .await?;
    Ok(Json(FileRenameView {
        path: value.path,
        new_path: value.new_path,
    }))
}

// formal: core — Encode the precise basename with the checked filename-star byte rule. | agent_file_rules::file_download_byte
pub(super) fn download_name(path: &str, sha256: &str) -> String {
    let path = path.as_bytes();
    let mut encoded = String::new();
    for &byte in &path[file_basename_start(path)..] {
        match file_download_byte(byte) {
            DownloadByte::Literal(byte) => encoded.push(char::from(byte)),
            DownloadByte::Escaped(high, low) => {
                encoded.push('%');
                encoded.push(char::from(high));
                encoded.push(char::from(low));
            }
        }
    }
    format!("attachment; filename=\"file-{sha256}\"; filename*=UTF-8''{encoded}")
}

// formal: core — Forward context and delegated credential from the same verified observation. | agent_file_rules::file_resource
fn resource_parts(
    resource: &Option<AuthenticatedResourceCaller>,
) -> (
    Option<&layer2_core::resource_access::CallerContext>,
    Option<&str>,
) {
    file_resource(resource.as_ref().map(|resource| {
        (
            &resource.context,
            resource.credential.as_ref().map(DelegatedCredential::value),
        )
    }))
}

// formal: core — Forward the context from the shared resource observation. | agent_file_rules::file_resource
fn context(
    resource: &Option<AuthenticatedResourceCaller>,
) -> Option<&layer2_core::resource_access::CallerContext> {
    resource_parts(resource).0
}

// formal: core — Forward the delegated credential from the shared resource observation. | agent_file_rules::file_resource
fn credential(resource: &Option<AuthenticatedResourceCaller>) -> Option<&str> {
    resource_parts(resource).1
}

pub(super) struct FileProblem(AgentFileError);
impl From<AgentFileError> for FileProblem {
    fn from(error: AgentFileError) -> Self {
        Self(error)
    }
}
impl IntoResponse for FileProblem {
    // formal: core — Delegate the exact retained access or capacity failure or render the checked file problem. | agent_file_rules::file_failure
    fn into_response(self) -> Response {
        let reason = match self.0 {
            AgentFileError::Access(error) => FileFailure::Access(error),
            AgentFileError::RuntimeCapacity(error) => FileFailure::Capacity(error),
            AgentFileError::NotFound => FileFailure::NotFound,
            AgentFileError::TooLarge => FileFailure::TooLarge,
            AgentFileError::Invalid => FileFailure::Invalid,
            AgentFileError::NameTooLong => FileFailure::NameTooLong,
            AgentFileError::NotReady => FileFailure::NotReady,
            AgentFileError::Conflict => FileFailure::Conflict,
            AgentFileError::RenameDisabled => FileFailure::RenameDisabled,
            AgentFileError::NameTaken => FileFailure::NameTaken,
            AgentFileError::RenamePermission => FileFailure::RenamePermission,
            AgentFileError::Unsupported => FileFailure::Unsupported,
            AgentFileError::Unavailable => FileFailure::Unavailable,
        };
        match file_failure(reason) {
            FileReply::Access(error) => {
                super::resource_access_problem::ResourceProblem(error).into_response()
            }
            FileReply::Capacity(error) => super::problems::runtime_capacity(error),
            FileReply::Problem(status, code, detail) => {
                let status = StatusCode::from_u16(status).expect("reviewed file refusal status");
                super::problem_response(status, super::problem_document(status, code, detail, code))
            }
        }
    }
}

#[cfg(test)]
#[path = "agent_filesystem_tests.rs"]
mod tests;
