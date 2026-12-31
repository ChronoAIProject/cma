//! REST projection of administrator notification commands.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use cma_notifications::{
    service::{AdminAudience, AdminMessage, NotificationLink, SendError},
    store::MongoNotifications,
};
use cma_types::{AgentId, Caller, SandboxId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("notifications_spec.rs");
use utoipa::ToSchema;

use crate::AuthenticatedCaller;

#[path = "notifications/inbox.rs"]
pub mod inbox;

use crate::rest::{
    problem_document, problem_response, BodyProblem, IdempotencyKey, ProblemDocument,
};

#[derive(Deserialize, ToSchema)]
#[serde(
    tag = "kind",
    content = "recipient",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
pub enum AudienceBody {
    Direct(String),
    Broadcast,
}

impl From<AudienceBody> for AdminAudience {
    // formal: core — Preserve the target tag and exact direct subject. | notifications::notification_audience
    fn from(value: AudienceBody) -> Self {
        notification_audience(value)
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
pub enum LinkBody {
    Sandbox(String),
    Agent(String),
    PlatformSettings,
}

impl From<LinkBody> for NotificationLink {
    // formal: core — Wrap the exact navigation target. | notifications::notification_link
    fn from(value: LinkBody) -> Self {
        notification_link(value)
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    target: AudienceBody,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SendRequest {
    preview_id: String,
    target: AudienceBody,
    text: String,
    link: Option<LinkBody>,
}

#[derive(Serialize, ToSchema)]
struct PreviewResponse {
    id: String,
    recipients: u64,
    /// Expiry expressed as Unix seconds.
    expires_at: i64,
}

#[derive(Serialize, ToSchema)]
struct SendResponse {
    id: String,
}

/// Executable operations behind the administrator routes.
#[async_trait::async_trait]
pub trait AdminNotificationStore: Send + Sync {
    async fn preview(
        &self,
        caller: &Caller,
        target: AdminAudience,
        now: i64,
    ) -> Result<cma_notifications::service::AdminPreview, SendError>;
    async fn send(
        &self,
        caller: &Caller,
        key: &str,
        preview: &str,
        message: &AdminMessage,
        now: i64,
    ) -> Result<String, SendError>;
    async fn withdraw(
        &self,
        caller: &Caller,
        key: &str,
        id: &str,
        now: i64,
    ) -> Result<Option<String>, SendError>;
}

#[async_trait::async_trait]
impl AdminNotificationStore for MongoNotifications {
    // formal: no decision — Forward the extracted preview request to its store.
    async fn preview(
        &self,
        caller: &Caller,
        target: AdminAudience,
        now: i64,
    ) -> Result<cma_notifications::service::AdminPreview, SendError> {
        self.preview_admin(caller, target, now).await
    }

    // formal: no decision — Forward the extracted send request to its store.
    async fn send(
        &self,
        caller: &Caller,
        key: &str,
        preview: &str,
        message: &AdminMessage,
        now: i64,
    ) -> Result<String, SendError> {
        self.send_admin(caller, key, preview, message, now).await
    }

    // formal: no decision — Forward the extracted withdrawal request to its store.
    async fn withdraw(
        &self,
        caller: &Caller,
        key: &str,
        id: &str,
        now: i64,
    ) -> Result<Option<String>, SendError> {
        self.withdraw_admin(caller, key, id, now).await
    }
}

/// Mount administrator notification commands behind the normal REST authentication.
// formal: no decision — Register the administrator routes, extractors and cache policy.
pub fn admin_router(store: Arc<dyn AdminNotificationStore>) -> Router {
    Router::new()
        .route("/api/v1/admin/notifications/preview", post(preview))
        .route("/api/v1/admin/notifications", post(send))
        .route("/api/v1/admin/notifications/{id}/withdraw", post(withdraw))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(store)
        .layer(axum::middleware::map_response(private_no_store))
}

#[utoipa::path(post, path = "/api/v1/admin/notifications/preview", tag = "administration",
    request_body = PreviewRequest,
    responses(
        (status = 200, body = PreviewResponse),
        (status = 400, description = "invalid_notification or invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Forward the extracted preview and encode the observed result. | notifications::notification_timestamp
fn preview(
    State(store): State<Arc<dyn AdminNotificationStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<PreviewRequest>, JsonRejection>,
) -> impl std::future::Future<Output = Response> + Send {
    let clock = now_seconds(body.is_ok());
    async move {
        let Json(body) = match body {
            Ok(body) => body,
            Err(error) => return BodyProblem::from(error).into_response(),
        };
        let now = match clock {
            Ok(now) => now,
            Err(error) => return failure(error),
        };
        match store.preview(&caller, body.target.into(), now).await {
            Ok(preview) => Json(PreviewResponse {
                id: preview.id,
                recipients: preview.recipients,
                expires_at: preview.expires_at,
            })
            .into_response(),
            Err(error) => failure(error),
        }
    }
}

#[utoipa::path(post, path = "/api/v1/admin/notifications", tag = "administration",
    params(("Idempotency-Key" = String, Header)), request_body = SendRequest,
    responses(
        (status = 201, body = SendResponse),
        (status = 400, description = "invalid_notification, invalid_json, missing_idempotency_key or invalid_idempotency_key", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "notification_preview_changed, notification_no_recipients or idempotency_key_reused", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "invalid_json", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 429, description = "notification_capacity", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Forward the extracted send and encode the observed result. | notifications::notification_timestamp
fn send(
    State(store): State<Arc<dyn AdminNotificationStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    key: IdempotencyKey,
    body: Result<Json<SendRequest>, JsonRejection>,
) -> impl std::future::Future<Output = Response> + Send {
    let key = key.into_required_value();
    let clock = now_seconds(key.is_ok() && body.is_ok());
    async move {
        let key = match key {
            Ok(key) => key,
            Err(error) => return error.into_response(),
        };
        let Json(body) = match body {
            Ok(body) => body,
            Err(error) => return BodyProblem::from(error).into_response(),
        };
        let now = match clock {
            Ok(now) => now,
            Err(error) => return failure(error),
        };
        let message = AdminMessage {
            target: body.target.into(),
            text: body.text,
            link: body.link.map(Into::into),
        };
        match store
            .send(&caller, &key, &body.preview_id, &message, now)
            .await
        {
            Ok(id) => (StatusCode::CREATED, Json(SendResponse { id })).into_response(),
            Err(error) => failure(error),
        }
    }
}

#[utoipa::path(post, path = "/api/v1/admin/notifications/{id}/withdraw", tag = "administration",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses(
        (status = 200, body = SendResponse),
        (status = 400, description = "invalid_notification, missing_idempotency_key or invalid_idempotency_key", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "not_authenticated", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "forbidden", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "notification_not_found", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "idempotency_key_reused", body = ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "notification_unavailable", body = ProblemDocument, content_type = "application/problem+json")
    ))]
// formal: core — Apply the clock check and project the observed withdrawal response. | notifications::notification_timestamp
fn withdraw(
    State(store): State<Arc<dyn AdminNotificationStore>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
) -> impl std::future::Future<Output = Response> + Send {
    let key = key.into_required_value();
    let observed_clock = key.as_ref().ok().and_then(|_| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|time| time.as_millis())
    });
    let now = notification_timestamp(observed_clock);
    async move {
        let key = match key {
            Ok(key) => key,
            Err(error) => return error.into_response(),
        };
        let now = match now {
            Ok(now) => now,
            Err(error) => return failure(error),
        };
        render_withdrawal(store.withdraw(&caller, &key, &id, now).await)
    }
}

// formal: core — Supply the observed whole seconds to the notification clock rule. | notifications::notification_timestamp
fn now_seconds(read_clock: bool) -> Result<i64, SendError> {
    let observed = read_clock.then(SystemTime::now).and_then(|time| {
        time.duration_since(UNIX_EPOCH)
            .ok()
            .map(|elapsed| u128::from(elapsed.as_secs()))
    });
    notification_timestamp(observed)
}

// formal: no decision — Set the private cache policy on every response.
async fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// HTTP status, problem slug, detail and machine code.
pub type NotificationProblem = (u16, &'static str, &'static str, &'static str);

/// Project the notification service refusal to its existing public problem.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_failure_result(error, result)))]
pub fn notification_failure(error: SendError) -> NotificationProblem {
    match error {
        SendError::Forbidden => (
            403,
            "forbidden",
            "This caller cannot send notifications to this audience.",
            "forbidden",
        ),
        SendError::Invalid => (
            400,
            "invalid-notification",
            "The notification request is invalid.",
            "invalid_notification",
        ),
        SendError::Reconfirm => (
            409,
            "notification-preview-changed",
            "Preview the audience again before sending.",
            "notification_preview_changed",
        ),
        SendError::NoRecipients => (
            409,
            "notification-no-recipients",
            "No registered users match this audience.",
            "notification_no_recipients",
        ),
        SendError::Conflict => (
            409,
            "idempotency-key-reused",
            "This request key was used for a different notification.",
            "idempotency_key_reused",
        ),
        SendError::Capacity => (
            429,
            "notification-capacity",
            "This audience has reached its notification limit.",
            "notification_capacity",
        ),
        SendError::Unavailable | SendError::Corrupt => (
            503,
            "notification-unavailable",
            "Notifications are temporarily unavailable.",
            "notification_unavailable",
        ),
    }
}

/// A successful withdrawal retains the original item ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WithdrawalResponse<Id> {
    Item(Id),
    Problem(NotificationProblem),
}

/// Encode a withdrawn item or the exact refusal selected by the service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures withdrawal_response_result(observed, result)))]
pub fn withdrawal_response<Id>(observed: Result<Option<Id>, SendError>) -> WithdrawalResponse<Id> {
    match observed {
        Ok(Some(id)) => WithdrawalResponse::Item(id),
        Ok(None) => WithdrawalResponse::Problem((
            404,
            "notification-not-found",
            "The notification was not found.",
            "notification_not_found",
        )),
        Err(SendError::Forbidden) => WithdrawalResponse::Problem((
            403,
            "forbidden",
            "This caller cannot withdraw notifications.",
            "forbidden",
        )),
        Err(error) => WithdrawalResponse::Problem(notification_failure(error)),
    }
}

/// An unavailable clock or an instant outside the signed timestamp range refuses the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_timestamp_result(observed, result)))]
pub fn notification_timestamp(observed: Option<u128>) -> Result<i64, SendError> {
    match observed {
        Some(value) if value <= i64::MAX as u128 => Ok(value as i64),
        _ => Err(SendError::Unavailable),
    }
}

// formal: core — Render the proved notification problem without changing its fields. | notifications::notification_failure
fn failure(error: SendError) -> Response {
    render_problem(notification_failure(error))
}

// formal: no decision — Encode the supplied status, slug, detail and code as problem JSON.
fn render_problem((status, slug, detail, code): NotificationProblem) -> Response {
    let status = StatusCode::from_u16(status).expect("reviewed notification status");
    problem_response(status, problem_document(status, slug, detail, code))
}

// formal: core — Apply the withdrawal projection and encode the selected response. | notifications::withdrawal_response
fn render_withdrawal(observed: Result<Option<String>, SendError>) -> Response {
    match withdrawal_response(observed) {
        WithdrawalResponse::Item(id) => Json(SendResponse { id }).into_response(),
        WithdrawalResponse::Problem(problem) => render_problem(problem),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_audience_result(value, result)))]
#[doc(hidden)]
pub fn notification_audience(value: AudienceBody) -> AdminAudience {
    match value {
        AudienceBody::Direct(subject) => AdminAudience::Direct(subject),
        AudienceBody::Broadcast => AdminAudience::Broadcast,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_link_result(value, result)))]
#[doc(hidden)]
pub fn notification_link(value: LinkBody) -> NotificationLink {
    match value {
        LinkBody::Sandbox(id) => NotificationLink::Sandbox(SandboxId(id)),
        LinkBody::Agent(id) => NotificationLink::Agent(AgentId(id)),
        LinkBody::PlatformSettings => NotificationLink::PlatformSettings,
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(preview, send, withdraw),
    components(schemas(
        AudienceBody,
        LinkBody,
        PreviewRequest,
        SendRequest,
        PreviewResponse,
        SendResponse,
        ProblemDocument
    ))
)]
struct AdminNotificationsApi;

// formal: no decision — Return the derived OpenAPI fragment.
pub fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;
    AdminNotificationsApi::openapi()
}
