//! REST projection of the authenticated person's inbox.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        DefaultBodyLimit, Path, Query, State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Extension, Json, Router,
};
use cma_notifications::{
    inbox::{plan_inbox_subject, InboxSubject},
    rules::CredentialClass,
    service::SendError,
    store::{InboxEntry, InboxPage, MongoInbox},
};
use cma_types::SubjectId;
use serde::Deserialize;
use utoipa::{OpenApi, ToSchema};

use super::{notification_timestamp, private_no_store, render_problem, NotificationProblem};
use crate::{
    auth::AuthMethod,
    rest::{BodyProblem, ProblemDocument},
    AuthenticatedCaller,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inbox_spec.rs");

/// Credential evidence passed by the authenticated application composition.
#[derive(Clone)]
pub struct NotificationCredential {
    pub subject: SubjectId,
    pub class: CredentialClass,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    cursor: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ReadAllRequest {
    watermark: String,
}

/// The JSON shape of an inbox item.
#[derive(ToSchema)]
#[allow(dead_code)]
struct NotificationItem {
    id: String,
    text: String,
    read: bool,
    link: Option<InboxLink>,
}

#[derive(Deserialize, ToSchema)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
#[allow(dead_code)]
enum InboxLink {
    Sandbox(String),
    Agent(String),
    PlatformSettings,
    Usage,
}

/// A page, with a whole-inbox unread count and the observed read-all boundary.
#[derive(ToSchema)]
#[allow(dead_code)]
struct NotificationPage {
    items: Vec<NotificationItem>,
    unread_count: u64,
    watermark: Option<String>,
    next: Option<String>,
}

#[async_trait::async_trait]
pub trait NotificationInboxStore: Send + Sync {
    async fn list(
        &self,
        owner: InboxSubject<'_>,
        cursor: Option<&str>,
        now: i64,
    ) -> Result<InboxPage, SendError>;
    async fn open(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<InboxEntry>, SendError>;
    async fn mark_read(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<()>, SendError>;
    async fn mark_all_read(
        &self,
        owner: InboxSubject<'_>,
        watermark: &str,
    ) -> Result<Option<()>, SendError>;
    async fn present(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<i64>, SendError>;
}

#[async_trait::async_trait]
impl NotificationInboxStore for MongoInbox {
    // formal: no decision — Forward the authenticated list request.
    async fn list(
        &self,
        owner: InboxSubject<'_>,
        cursor: Option<&str>,
        now: i64,
    ) -> Result<InboxPage, SendError> {
        MongoInbox::list(self, owner, cursor, now).await
    }

    // formal: no decision — Forward the authenticated detail request.
    async fn open(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<InboxEntry>, SendError> {
        MongoInbox::open(self, owner, id, now).await
    }

    // formal: no decision — Forward the authenticated mark-one request.
    async fn mark_read(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<()>, SendError> {
        MongoInbox::mark_read(self, owner, id, now).await
    }

    // formal: no decision — Forward the authenticated mark-all request.
    async fn mark_all_read(
        &self,
        owner: InboxSubject<'_>,
        watermark: &str,
    ) -> Result<Option<()>, SendError> {
        MongoInbox::mark_all_read(self, owner, watermark).await
    }

    // formal: no decision — Forward the authenticated presentation receipt.
    async fn present(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        now: i64,
    ) -> Result<Option<i64>, SendError> {
        MongoInbox::present(self, owner, id, now).await
    }
}

// formal: no decision — Register the signed-in inbox routes with their state and response headers.
pub fn inbox_router(store: Arc<dyn NotificationInboxStore>) -> Router {
    Router::new()
        .route("/api/v1/notifications", get(list))
        .route("/api/v1/notifications/{id}", get(open))
        .route("/api/v1/notifications/{id}/read", put(mark_read))
        .route("/api/v1/notifications/read-all", post(mark_all_read))
        .route("/api/v1/notifications/{id}/presentation", put(present))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(store)
        .layer(axum::middleware::map_response(private_no_store))
}

#[utoipa::path(get, path = "/api/v1/notifications", tag = "notifications",
    description = "List your notifications and unread count with a live personal sign-in or a direct personal key. Available when notifications are enabled.",
    params(("cursor" = Option<String>, Query, description = "The next cursor returned for this inbox.")),
    responses(
        (status = 200, body = NotificationPage),
        (status = 400, description = "invalid_notification", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Admit the verified subject, then dispatch the decoded page request. | notifications::inbox::inbox_request_owner
async fn list(
    State(store): State<Arc<dyn NotificationInboxStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    evidence: Option<Extension<NotificationCredential>>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let Some(owner) = owner(&caller.subject, method, &evidence) else {
        return forbidden();
    };
    let Ok(Query(query)) = query else {
        return failure(SendError::Invalid);
    };
    let now = match now_millis() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    match store.list(owner, query.cursor.as_deref(), now).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

#[utoipa::path(get, path = "/api/v1/notifications/{id}", tag = "notifications",
    description = "Open an item in your inbox with a live personal sign-in or a direct personal key.",
    params(("id" = String, Path, description = "Notification ID returned by the inbox.")),
    responses(
        (status = 200, body = NotificationItem),
        (status = 400, description = "invalid_notification", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "notification_not_found", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Admit the verified subject, then project the observed visible item. | notifications::inbox::inbox_request_owner
async fn open(
    State(store): State<Arc<dyn NotificationInboxStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    evidence: Option<Extension<NotificationCredential>>,
    Path(id): Path<String>,
) -> Response {
    let Some(owner) = owner(&caller.subject, method, &evidence) else {
        return forbidden();
    };
    let now = match now_millis() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    match store.open(owner, &id, now).await {
        Ok(Some(item)) => Json(item).into_response(),
        Ok(None) => missing(),
        Err(error) => failure(error),
    }
}

#[utoipa::path(put, path = "/api/v1/notifications/{id}/read", tag = "notifications",
    description = "Mark one item in your inbox as read. Browser writes require an allowed Origin. Direct personal keys are supported.",
    params(("id" = String, Path, description = "Notification ID returned by the inbox.")),
    responses(
        (status = 204),
        (status = 400, description = "invalid_notification", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "notification_not_found", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Send mark-one for the admitted subject and exact path item. | notifications::inbox::inbox_request_owner
async fn mark_read(
    State(store): State<Arc<dyn NotificationInboxStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    evidence: Option<Extension<NotificationCredential>>,
    Path(id): Path<String>,
) -> Response {
    let Some(owner) = owner(&caller.subject, method, &evidence) else {
        return forbidden();
    };
    let now = match now_millis() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    mutation(store.mark_read(owner, &id, now).await)
}

#[utoipa::path(post, path = "/api/v1/notifications/read-all", tag = "notifications",
    description = "Mark your inbox read through its returned watermark. Browser writes require an allowed Origin. Direct personal keys are supported.",
    request_body = ReadAllRequest,
    responses(
        (status = 204),
        (status = 400, description = "invalid_notification or invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Send the returned watermark to the admitted subject's inbox. | notifications::inbox::inbox_request_owner
async fn mark_all_read(
    State(store): State<Arc<dyn NotificationInboxStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    evidence: Option<Extension<NotificationCredential>>,
    body: Result<Json<ReadAllRequest>, JsonRejection>,
) -> Response {
    let Some(owner) = owner(&caller.subject, method, &evidence) else {
        return forbidden();
    };
    let Json(body) = match body {
        Ok(body) => body,
        Err(error) => return BodyProblem::from(error).into_response(),
    };
    mutation(store.mark_all_read(owner, &body.watermark).await)
}

#[utoipa::path(put, path = "/api/v1/notifications/{id}/presentation", tag = "notifications",
    description = "Record foreground presentation with your live browser credential or direct personal key.",
    params(("id" = String, Path, description = "Notification ID returned by the inbox.")),
    responses(
        (status = 204),
        (status = 400, description = "invalid_notification", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "notification_not_found", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Send the verified credential class and exact item for a presentation receipt. | notifications::inbox::inbox_request_owner
async fn present(
    State(store): State<Arc<dyn NotificationInboxStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    evidence: Option<Extension<NotificationCredential>>,
    Path(id): Path<String>,
) -> Response {
    let Some(owner) = owner(&caller.subject, method, &evidence) else {
        return forbidden();
    };
    let now = match now_millis() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    mutation(store.present(owner, &id, now).await)
}

// formal: core — Bind the authenticated subject and optional exact custody evidence. | notifications::inbox::inbox_request_owner
fn owner<'a>(
    subject: &'a SubjectId,
    method: Option<Extension<AuthMethod>>,
    evidence: &Option<Extension<NotificationCredential>>,
) -> Option<InboxSubject<'a>> {
    inbox_request_owner(
        subject.as_str(),
        method.is_some(),
        evidence
            .as_ref()
            .map(|Extension(value)| (value.subject.as_str(), value.class)),
    )
}

/// Select the owner only from authenticated, matching, non-binding evidence.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_owner_result(subject, binding, evidence, result)))]
pub fn inbox_request_owner<'a>(
    subject: &'a str,
    binding: bool,
    evidence: Option<(&str, CredentialClass)>,
) -> Option<InboxSubject<'a>> {
    match evidence {
        Some((verified, class)) if !binding => plan_inbox_subject(subject, verified, class),
        _ => None,
    }
}

// formal: core — Supply the observed Unix milliseconds to the notification timestamp rule. | notifications::notification_timestamp
fn now_millis() -> Result<i64, SendError> {
    notification_timestamp(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|value| value.as_millis()),
    )
}

// formal: core — Encode the proved HTTP status for the observed mutation outcome. | notifications::inbox::inbox_mutation_status
fn mutation<T>(result: Result<Option<T>, SendError>) -> Response {
    match inbox_mutation_status(result) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(Some(error)) => failure(error),
        Err(None) => missing(),
    }
}

/// Preserve the outcome and distinguish absence from a service refusal.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_result(observed, result)))]
pub fn inbox_mutation_status<T>(
    observed: Result<Option<T>, SendError>,
) -> Result<(), Option<SendError>> {
    match observed {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(None),
        Err(error) => Err(Some(error)),
    }
}

// formal: core — Encode the notification service's refusal. | notifications::inbox::inbox_problem
fn failure(error: SendError) -> Response {
    render_problem(inbox_problem(error))
}

#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbox_problem_result(error, result)))]
pub fn inbox_problem(error: SendError) -> NotificationProblem {
    match error {
        SendError::Forbidden => (
            403,
            "forbidden",
            "This caller cannot access this inbox.",
            "forbidden",
        ),
        SendError::Invalid => (
            400,
            "invalid-notification",
            "The notification request is invalid.",
            "invalid_notification",
        ),
        _ => (
            503,
            "notification-unavailable",
            "Notifications are temporarily unavailable.",
            "notification_unavailable",
        ),
    }
}

// formal: core — Render the credential rejection through the inbox problem rule. | notifications::inbox::inbox_problem
fn forbidden() -> Response {
    failure(SendError::Forbidden)
}

// formal: no decision — Encode the public response for an absent inbox item.
fn missing() -> Response {
    render_problem((
        404,
        "notification-not-found",
        "The notification was not found.",
        "notification_not_found",
    ))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, open, mark_read, mark_all_read, present),
    components(schemas(NotificationPage, NotificationItem, ReadAllRequest, InboxLink))
)]
struct InboxApi;

// formal: no decision — Return the derived OpenAPI fragment.
pub fn document() -> utoipa::openapi::OpenApi {
    InboxApi::openapi()
}
