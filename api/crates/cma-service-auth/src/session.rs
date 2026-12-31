//! Credential-free session view for a server-side portal bridge. The caller
//! supplies a real NyxID bearer; this route creates no independent login cookie.
use crate::{AuthError, NyxIdAuth, Principal};
use axum::{
    extract::State,
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use std::sync::Arc;

pub(crate) mod view;

// formal: no decision — Attach the fixed endpoint and forward the supplied verifier as state.
pub fn router(auth: NyxIdAuth) -> Router {
    Router::new()
        .route("/auth/session", get(read))
        .with_state(Arc::new(auth))
}
// formal: core — Return the admitted issuer principal through the exact session view. | HTTP boundary | The issuer supplies authentication and Axum serializes only the admitted response. | session::view::session_view
async fn read(
    State(auth): State<Arc<NyxIdAuth>>,
    headers: HeaderMap,
) -> Result<Response, AuthError> {
    let principal = auth.authenticate(&headers).await?;
    Ok(session_response(&principal))
}

// formal: core — Serialize the exact admitted principal projection with no-store. | HTTP boundary | Axum and JSON supply the transport representation. | session::view::session_view
pub(crate) fn session_response(principal: &Principal) -> Response {
    let view = view::session_view(&principal.subject, &principal.permissions, principal.expires_at);
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "authenticated": view.authenticated,
            "subject": view.subject,
            "permissions": view.permissions,
            "expires_at": view.expires_at,
        })),
    )
        .into_response()
}
