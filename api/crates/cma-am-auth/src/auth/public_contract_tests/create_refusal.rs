use std::sync::Arc;

use axum::{middleware::from_fn_with_state, routing::post, Router};
use layer1_public::rest::create_refusal::CREATE_PATHS;

use crate::auth::{attach_subject, AuthState};

pub(super) fn setting(scenario: &str) -> (&str, Option<bool>) {
    match scenario {
        "auth_create_refusal_disabled" => ("auth_store_unavailable", Some(false)),
        "auth_create_refusal_enabled" => ("auth_store_unavailable", Some(true)),
        _ => (scenario, None),
    }
}

pub(super) fn router(auth: Arc<AuthState>, evidence: Option<bool>) -> Router {
    if let Some(enabled) = evidence {
        let auth = auth.with_create_refusal_evidence(enabled);
        CREATE_PATHS
            .iter()
            .fold(Router::new(), |router, path| {
                router.route(path, post(unexpected_create))
            })
            .route_layer(from_fn_with_state(auth, attach_subject))
    } else {
        super::super::flow::router(auth.clone()).layer(from_fn_with_state(auth, attach_subject))
    }
}

async fn unexpected_create() -> axum::http::StatusCode {
    panic!("authentication failure reached the create handler")
}
