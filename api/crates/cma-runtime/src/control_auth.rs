//! Optional per-runtime authentication for direct in-cluster transport.
//! Legacy OpenSandbox deployments retain their provider proxy authentication.
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use cma_runtime::control_credentials::{
    control_request_exempt, control_token_valid, single_control_token,
};
use std::sync::Arc;
use subtle::ConstantTimeEq;

pub(crate) struct ControlAuth(String);

impl ControlAuth {
    // formal: core — Validate the environment token before removing it and exposing auth state. | control_credentials::control_token_valid
    pub(crate) fn from_environment() -> Result<Option<Arc<Self>>, String> {
        let Ok(value) = std::env::var("CHRONO_RUNTIME_CONTROL_TOKEN") else {
            return Ok(None);
        };
        let auth = Self::from_token(value)?;
        // Runtime children are spawned with explicit environment maps. Also
        // remove the bootstrap value from the supervisor's process environment.
        std::env::remove_var("CHRONO_RUNTIME_CONTROL_TOKEN");
        Ok(Some(auth))
    }

    // formal: core — Use the exact checked token spelling to construct direct auth state. | control_credentials::control_token_valid
    pub(crate) fn from_token(value: String) -> Result<Arc<Self>, String> {
        if !control_token_valid(value.as_bytes()) {
            return Err("CHRONO_RUNTIME_CONTROL_TOKEN must be a 256-bit hexadecimal token".into());
        }
        Ok(Arc::new(Self(value)))
    }
}

// formal: core — Apply the exact path exemptions and a single header before the constant-time comparison. | control_credentials::control_request_exempt
pub(crate) async fn authenticate(
    State(auth): State<Arc<ControlAuth>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if control_request_exempt(request.uri().path().as_bytes()) {
        return Ok(next.run(request).await);
    }
    let mut values = request.headers().get_all("x-cma-runtime-token").iter();
    let first = values.next().map(|value| value.as_bytes());
    let value =
        single_control_token(first, values.next().is_some()).ok_or(StatusCode::UNAUTHORIZED)?;
    if !bool::from(auth.0.as_bytes().ct_eq(value)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, routing::get, Router};
    use tower::ServiceExt;
    #[tokio::test]
    async fn control_auth_requires_one_exact_token_but_allows_liveness() {
        let token = uuid::Uuid::new_v4().simple().to_string().repeat(2);
        let app = Router::new()
            .route("/control", get(|| async { "private" }))
            .route("/livez", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn_with_state(
                Arc::new(ControlAuth(token.clone())),
                authenticate,
            ));
        for (path, values, expected) in [
            ("/control", vec![], 401),
            ("/control", vec!["wrong".to_owned()], 401),
            ("/control", vec![token.clone(), token.clone()], 401),
            ("/control", vec![token], 200),
            ("/livez", vec![], 200),
        ] {
            let mut request = Request::builder().uri(path);
            for value in values {
                request = request.header("x-cma-runtime-token", value)
            }
            assert_eq!(
                app.clone()
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap()
                    .status()
                    .as_u16(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn only_literal_health_paths_bypass_the_control_token() {
        let token = "a".repeat(64);
        let auth = ControlAuth::from_token(token.clone()).unwrap();
        assert!(ControlAuth::from_token("A".repeat(64)).is_err());
        assert!(ControlAuth::from_token("a".repeat(63)).is_err());
        let app = Router::new()
            .fallback(|| async { "reached" })
            .layer(axum::middleware::from_fn_with_state(auth, authenticate));

        for (uri, headers, status) in [
            ("/livez", vec![], 200),
            ("/ready", vec![], 200),
            ("/readyz?detail=1", vec![], 200),
            ("/ready/", vec![], 401),
            ("/%72eady", vec![], 401),
            ("/control", vec![format!(" {token}")], 401),
            ("/control", vec![token.clone(), "wrong".into()], 401),
            ("/control", vec![token], 200),
        ] {
            let mut request = Request::builder().uri(uri);
            for value in headers {
                request = request.header("x-cma-runtime-token", value);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status, "{uri}");
        }
    }
}
