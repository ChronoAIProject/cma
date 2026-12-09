use super::{
    operator_audit::{Action, Metadata},
    operator_auth::Verifier,
};
use axum::{
    body::Bytes,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    middleware,
    response::Response,
    routing::post,
    Json, Router,
};
use std::net::SocketAddr;

pub(super) fn router(verifier: Verifier, route: &'static str, target: &'static str) -> Router {
    Router::new()
        .route(route, post(issue))
        .route_layer(middleware::from_fn_with_state(
            route,
            super::operator_audit::record,
        ))
        .with_state((verifier, target))
}

async fn issue(
    State((verifier, target)): State<(Verifier, &'static str)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut audit = Metadata {
        action: Action::Challenge,
        key_id: None,
    };
    let raw = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let grant = raw.filter(|_| body.is_empty()).and_then(|raw| {
        verifier.issue_challenge(
            peer,
            raw,
            target,
            time::OffsetDateTime::now_utc().unix_timestamp(),
        )
    });
    let Some((challenge, key_id)) = grant else {
        return audit.response(StatusCode::UNAUTHORIZED);
    };
    audit.key_id = Some(key_id);
    audit.response(([("cache-control", "no-store")], Json(challenge)))
}
