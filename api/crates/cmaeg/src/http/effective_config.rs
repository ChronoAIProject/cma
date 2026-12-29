use crate::{
    auth::SettingsReader,
    http::{problems, ManagementState},
};
use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use cma_effective_config::SnapshotReader;
use cmaeg_core::problem::ProblemCode;

pub(super) fn routes() -> Router<ManagementState> {
    Router::new()
        .route("/v1/admin/effective-config", get(read).head(head))
        .route_layer(axum::middleware::map_response(
            |response: Response| async move { problems::no_store(response) },
        ))
}

#[utoipa::path(
    get, path = "/v1/admin/effective-config", tag = "admin",
    security(("settingsBearer" = [])),
    responses((status = 200, description = "Redacted Event Gateway startup configuration", body = Object),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity or startup configuration is unavailable"))
)]
pub(crate) async fn read(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state)
}

#[utoipa::path(
    head, path = "/v1/admin/effective-config", tag = "admin",
    security(("settingsBearer" = [])),
    responses((status = 200, description = "Startup configuration is available"),
        (status = 401, description = "A valid bearer token is required"),
        (status = 403, description = "The cma:admin:settings permission is required"),
        (status = 503, description = "Identity or startup configuration is unavailable"))
)]
pub(crate) async fn head(_: SettingsReader, State(state): State<ManagementState>) -> Response {
    snapshot(&state)
}

fn snapshot(state: &ManagementState) -> Response {
    let Some(snapshot) = state.effective_config.startup_snapshot() else {
        return problems::problem(
            StatusCode::SERVICE_UNAVAILABLE,
            ProblemCode::ProviderUnavailable,
            "effective_config_unavailable",
        );
    };
    let mut response = Response::new(Body::from(snapshot.bytes().to_vec()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

#[cfg(test)]
mod tests {
    use crate::{
        auth::owner_keys::tests::OwnerFixture,
        effective_config::{self, registry, StartupConfiguration},
        http::ManagementState,
        providers::ProviderClient,
        records::RecordClient,
    };
    use axum::{
        body::{to_bytes, Body, Bytes},
        http::{header, Method, Request, StatusCode},
        response::Response,
    };
    use cma_effective_config::{Origin, SnapshotReader, MAX_SNAPSHOT_BYTES};
    use serde_json::{json, Value};
    use std::{sync::Arc, time::Duration};
    use tower::ServiceExt;

    async fn response_bytes(response: Response, limit: usize) -> Bytes {
        tokio::time::timeout(
            Duration::from_secs(5),
            to_bytes(response.into_body(), limit),
        )
        .await
        .expect("effective config response body did not complete")
        .unwrap()
    }

    #[tokio::test]
    async fn authenticated_readback_serves_the_installed_payload() {
        const TOKEN: &str = "fixture-settings";
        let auth = OwnerFixture::start("settings-reader").await;
        {
            let mut claims = auth.claims.lock().unwrap();
            let issuer = claims["iss"].as_str().unwrap();
            let resource = format!("{issuer}/api/v1/proxy/s/cma-event-gateway");
            claims["token_type"] = json!("access");
            claims["exp"] = json!(4_102_444_800_u64);
            claims["resource"] = json!([resource]);
            claims["permissions"] = json!(["cma:admin:settings"]);
        }
        let config = crate::serve_routed::tests::config();
        let providers = ProviderClient::new(
            config.providers,
            config.provider_connect_timeout,
            config.provider_request_timeout,
            config.provider_max_inflight,
        )
        .unwrap();
        let state = ManagementState::new(
            Arc::new(providers),
            Arc::new(RecordClient::new(&config.management.cma_base_url, "fixture").unwrap()),
            Arc::new(auth.auth.clone()),
            config.management,
            config.channel_cache,
        );
        let app = crate::router_with_state(state.clone());
        let request = |method: Method, token: Option<&str>| {
            let mut builder = Request::builder()
                .method(method)
                .uri("/v1/admin/effective-config");
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let response = app.clone().oneshot(builder.body(Body::empty()).unwrap());
            async move {
                tokio::time::timeout(Duration::from_secs(5), response)
                    .await
                    .expect("effective config request did not complete")
                    .unwrap()
            }
        };

        let before = request(Method::GET, Some(TOKEN)).await;
        assert_eq!(before.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(before.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            before.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let problem = response_bytes(before, 4096).await;
        let problem: Value = serde_json::from_slice(&problem).unwrap();
        assert_eq!(problem["code"], "provider_unavailable");
        assert_eq!(problem["detail"], "effective_config_unavailable");
        auth.assert_access_token_introspection(&[TOKEN]);

        let completion = StartupConfiguration::new()
            .run(async {
                effective_config::resolved(&registry::HTTP_PORT, 18_091, Origin::Derived);
                effective_config::publish(&state.effective_config)
            })
            .await;
        tokio::time::timeout(Duration::from_secs(5), completion.finish())
            .await
            .expect("startup snapshot output did not complete");
        let installed = state.effective_config.startup_snapshot().unwrap();

        let after = request(Method::GET, Some(TOKEN)).await;
        assert_eq!(after.status(), StatusCode::OK);
        assert_eq!(after.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(after.headers()[header::CONTENT_TYPE], "application/json");
        let body = response_bytes(after, MAX_SNAPSHOT_BYTES).await;
        assert_eq!(body.as_ref(), installed.bytes());
        let snapshot: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(snapshot["service"], "event-gateway");
        let port = snapshot["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "http_listener_port")
            .unwrap();
        assert_eq!(port["value"], "18091");
        auth.assert_access_token_introspection(&[TOKEN; 2]);

        let head = request(Method::HEAD, Some(TOKEN)).await;
        assert_eq!(head.status(), StatusCode::OK);
        assert_eq!(head.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(head.headers()[header::CONTENT_TYPE], "application/json");
        assert!(response_bytes(head, 0).await.is_empty());
        auth.assert_access_token_introspection(&[TOKEN; 3]);

        // Keep the snapshot installed and remove the exact grant from the same bearer.
        auth.claims.lock().unwrap()["permissions"] = json!(["cma:*"]);
        let introspected = [TOKEN; 6];
        for (token, status, detail, after_get, after_head) in [
            (
                None,
                StatusCode::UNAUTHORIZED,
                "A valid NyxID bearer token is required.",
                3,
                3,
            ),
            (
                Some("nyx_fixture"),
                StatusCode::FORBIDDEN,
                "Event Gateway permission is required.",
                3,
                3,
            ),
            (
                Some(TOKEN),
                StatusCode::FORBIDDEN,
                "Event Gateway permission is required.",
                4,
                5,
            ),
        ] {
            let refused = request(Method::GET, token).await;
            assert_eq!(refused.status(), status);
            assert_eq!(refused.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                refused.headers()[header::CONTENT_TYPE],
                "application/problem+json"
            );
            let problem: Value =
                serde_json::from_slice(&response_bytes(refused, 4096).await).unwrap();
            assert_eq!(problem["code"], "not_authenticated");
            assert_eq!(problem["detail"], detail);
            auth.assert_access_token_introspection(&introspected[..after_get]);

            let refused = request(Method::HEAD, token).await;
            assert_eq!(refused.status(), status);
            assert_eq!(refused.headers()[header::CACHE_CONTROL], "no-store");
            assert!(response_bytes(refused, 0).await.is_empty());
            auth.assert_access_token_introspection(&introspected[..after_head]);
        }

        auth.claims.lock().unwrap()["permissions"] = json!(["cma:admin:settings"]);
        let restored = request(Method::GET, Some(TOKEN)).await;
        assert_eq!(restored.status(), StatusCode::OK);
        assert_eq!(
            response_bytes(restored, MAX_SNAPSHOT_BYTES).await.as_ref(),
            installed.bytes()
        );
        auth.assert_access_token_introspection(&introspected);
    }
}
