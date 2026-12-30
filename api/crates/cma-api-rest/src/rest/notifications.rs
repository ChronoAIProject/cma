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
use cma_types::{AgentId, SandboxId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AuthenticatedCaller;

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
enum AudienceBody {
    Direct(String),
    Broadcast,
}

impl From<AudienceBody> for AdminAudience {
    fn from(value: AudienceBody) -> Self {
        match value {
            AudienceBody::Direct(subject) => Self::Direct(subject),
            AudienceBody::Broadcast => Self::Broadcast,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum LinkBody {
    Sandbox(String),
    Agent(String),
    PlatformSettings,
}

impl From<LinkBody> for NotificationLink {
    fn from(value: LinkBody) -> Self {
        match value {
            LinkBody::Sandbox(id) => Self::Sandbox(SandboxId(id)),
            LinkBody::Agent(id) => Self::Agent(AgentId(id)),
            LinkBody::PlatformSettings => Self::PlatformSettings,
        }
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

/// Mount administrator notification commands behind the normal REST authentication.
pub fn admin_router(store: Arc<MongoNotifications>) -> Router {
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
    responses((status = 200, body = PreviewResponse), (status = 400, body = ProblemDocument),
        (status = 401, body = ProblemDocument), (status = 403, body = ProblemDocument),
        (status = 503, body = ProblemDocument)))]
async fn preview(
    State(store): State<Arc<MongoNotifications>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<PreviewRequest>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(error) => return BodyProblem::from(error).into_response(),
    };
    let now = match now_seconds() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    match store.preview_admin(&caller, body.target.into(), now).await {
        Ok(preview) => Json(PreviewResponse {
            id: preview.id,
            recipients: preview.recipients,
            expires_at: preview.expires_at,
        })
        .into_response(),
        Err(error) => failure(error),
    }
}

#[utoipa::path(post, path = "/api/v1/admin/notifications", tag = "administration",
    params(("Idempotency-Key" = String, Header)), request_body = SendRequest,
    responses((status = 201, body = SendResponse), (status = 400, body = ProblemDocument),
        (status = 401, body = ProblemDocument), (status = 403, body = ProblemDocument),
        (status = 409, body = ProblemDocument), (status = 429, body = ProblemDocument),
        (status = 503, body = ProblemDocument)))]
async fn send(
    State(store): State<Arc<MongoNotifications>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    key: IdempotencyKey,
    body: Result<Json<SendRequest>, JsonRejection>,
) -> Response {
    let key = match key.into_required_value() {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    let Json(body) = match body {
        Ok(body) => body,
        Err(error) => return BodyProblem::from(error).into_response(),
    };
    let now = match now_seconds() {
        Ok(now) => now,
        Err(error) => return failure(error),
    };
    let message = AdminMessage {
        target: body.target.into(),
        text: body.text,
        link: body.link.map(Into::into),
    };
    match store
        .send_admin(&caller, &key, &body.preview_id, &message, now)
        .await
    {
        Ok(id) => (StatusCode::CREATED, Json(SendResponse { id })).into_response(),
        Err(error) => failure(error),
    }
}

#[utoipa::path(post, path = "/api/v1/admin/notifications/{id}/withdraw", tag = "administration",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 200, body = SendResponse), (status = 400, body = ProblemDocument),
        (status = 401, body = ProblemDocument), (status = 403, body = ProblemDocument),
        (status = 404, body = ProblemDocument), (status = 409, body = ProblemDocument),
        (status = 503, body = ProblemDocument)))]
// formal: blocked — Axum extracts request authority and the clock supplies server time. The MongoDB transaction uses the verified withdrawal plan and returns its observed outcome for HTTP encoding. | notification_withdrawal_contract_requires_item_and_command_key
async fn withdraw(
    State(store): State<Arc<MongoNotifications>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
) -> Response {
    let key = match key.into_required_value() {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    let Ok(now_millis) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return failure(SendError::Unavailable);
    };
    let Ok(now_millis) = i64::try_from(now_millis.as_millis()) else {
        return failure(SendError::Unavailable);
    };
    match store.withdraw_admin(&caller, &key, &id, now_millis).await {
        Ok(Some(id)) => Json(SendResponse { id }).into_response(),
        Ok(None) => problem_response(
            StatusCode::NOT_FOUND,
            problem_document(
                StatusCode::NOT_FOUND,
                "notification-not-found",
                "The notification was not found.",
                "notification_not_found",
            ),
        ),
        Err(SendError::Forbidden) => problem_response(
            StatusCode::FORBIDDEN,
            problem_document(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This caller cannot withdraw notifications.",
                "forbidden",
            ),
        ),
        Err(error) => failure(error),
    }
}

fn now_seconds() -> Result<i64, SendError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| SendError::Unavailable)?;
    i64::try_from(elapsed.as_secs()).map_err(|_| SendError::Unavailable)
}

async fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

fn failure(error: SendError) -> Response {
    let (status, slug, detail, code) = match error {
        SendError::Forbidden => (
            StatusCode::FORBIDDEN,
            "forbidden",
            "This caller cannot send notifications to this audience.",
            "forbidden",
        ),
        SendError::Invalid => (
            StatusCode::BAD_REQUEST,
            "invalid-notification",
            "The notification request is invalid.",
            "invalid_notification",
        ),
        SendError::Reconfirm => (
            StatusCode::CONFLICT,
            "notification-preview-changed",
            "Preview the audience again before sending.",
            "notification_preview_changed",
        ),
        SendError::NoRecipients => (
            StatusCode::CONFLICT,
            "notification-no-recipients",
            "No registered users match this audience.",
            "notification_no_recipients",
        ),
        SendError::Conflict => (
            StatusCode::CONFLICT,
            "idempotency-key-reused",
            "This request key was used for a different notification.",
            "idempotency_key_reused",
        ),
        SendError::Capacity => (
            StatusCode::TOO_MANY_REQUESTS,
            "notification-capacity",
            "This audience has reached its notification limit.",
            "notification_capacity",
        ),
        SendError::Unavailable | SendError::Corrupt => (
            StatusCode::SERVICE_UNAVAILABLE,
            "notification-unavailable",
            "Notifications are temporarily unavailable.",
            "notification_unavailable",
        ),
    };
    problem_response(status, problem_document(status, slug, detail, code))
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

pub fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi as _;
    AdminNotificationsApi::openapi()
}
