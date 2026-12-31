use axum::{
    body::Body,
    http::{Request, StatusCode},
    middleware::from_fn_with_state,
    routing::post,
    Router,
};
use layer1_public::rest::create_refusal::{CREATE_PATHS, HEADER, NOT_ADMITTED};
use tower::ServiceExt;

use super::*;
use crate::auth::{attach_subject, persistence::MemoryAuthStore};

#[tokio::test]
async fn agent_manager_startup_switch_controls_create_refusal_evidence() {
    let bundle = "CHRONO_CREATE_REFUSAL_EVIDENCE_ENABLED=true";
    for (switches, expected) in [
        (vec![], None),
        (
            vec![("CHRONO_CREATE_REFUSAL_EVIDENCE_ENABLED", "true")],
            Some(NOT_ADMITTED),
        ),
        (
            vec![("CHRONO_FEATURE_SWITCHES", bundle)],
            Some(NOT_ADMITTED),
        ),
        (
            vec![
                ("CHRONO_FEATURE_SWITCHES", bundle),
                ("CHRONO_CREATE_REFUSAL_EVIDENCE_ENABLED", "false"),
            ],
            None,
        ),
    ] {
        let mut config = crate::config::configured_fixture(&switches).unwrap();
        config.auth_mode = AuthMode::Provider {
            base_url: "https://identity.example.test".into(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-value".into(),
            public_url: "https://cma.example.test".into(),
        };
        config.nyxid_public_url = Some("https://identity.example.test".into());
        let store = Arc::new(MemoryAuthStore::default());
        store.set_unavailable(true);
        let auth = Authentication::for_agent_manager(&config)
            .build_state(store, None)
            .unwrap();
        let path = CREATE_PATHS[0];
        let response = Router::new()
            .route(path, post(refused_create_handler))
            .route_layer(from_fn_with_state(auth, attach_subject))
            .oneshot(
                Request::post(path)
                    .header("cookie", "cma_session=fixture")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response
                .headers()
                .get_all(HEADER)
                .iter()
                .map(|v| v.to_str().unwrap())
                .collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>(),
        );
    }
}

async fn refused_create_handler() -> StatusCode {
    panic!("auth rejection reached create handler")
}

#[tokio::test]
async fn relay_account_deletion_is_a_typed_forbidden_problem() {
    use axum::{body::to_bytes, http::header};

    struct Erasing;
    #[async_trait::async_trait]
    impl provider_tool_relay::AuthoritySource for Erasing {
        type Credential = &'static str;

        async fn current(
            &self,
            _: &str,
            _: bool,
        ) -> Result<(url::Url, Self::Credential), Response> {
            Err(provider_tool_refusal(
                AdapterError::AccessRevoked.context("current relay authority"),
            ))
        }
    }
    let request = Request::post("/api/v1/provider-tools")
        .header(
            header::AUTHORIZATION,
            format!("Bearer cma_pt_{}_{}", "a".repeat(64), "b".repeat(64)),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        ))
        .unwrap();
    let response = provider_tool_relay::router(Erasing)
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let value: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(value["code"], "account_deletion_in_progress");
}
