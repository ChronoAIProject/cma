use axum::{routing::get, Json, Router};
use cma_am_auth::auth::keys::{KeyIssuer, KeyIssuerError};
use layer2_core::{ServiceId, SubjectId};
use serde_json::json;

#[tokio::test]
async fn catalog_recovery_resolves_scope_through_the_official_row() {
    let app = Router::new()
        .route(
            "/api/v1/services",
            get(|| async { Json(json!({"services": [
                {"id":"fixture-catalog","slug":"formalization","is_active":true}
            ]})) }),
        )
        .route(
            "/api/v1/user-services",
            get(|| async { Json(json!([
                {"id":"fixture-other","slug":"formalization-2","is_active":true,
                    "catalog_service_slug":"formalization","catalog_service_id":"wrong-catalog"},
                {"id":"fixture-official","slug":"formalization-17","is_active":true,
                    "catalog_service_slug":"formalization","catalog_service_id":"fixture-catalog"},
                {"id":"fixture-custom","slug":"personal","is_active":true}
            ])) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let issuer = KeyIssuer::new(reqwest::Client::new(), base, "fixture");
    let services = [ServiceId::new("formalization"), ServiceId::new("personal")];
    let result = issuer
        .resolves_all("fixture-owner-authority", &services)
        .await;
    assert!(result.unwrap());

    let github = ServiceId::new("api-github");
    let [official, custom] = services;
    let mut route_checked = false;
    let result = issuer
        .prepare_mint_with_connection(
            "fixture-operation",
            &SubjectId::new("fixture-owner"),
            "fixture-owner-authority",
            &[official, custom, github.clone()],
            (&github, "fixture-repository"),
            |routes| {
                assert_eq!(routes.len(), 2);
                assert_eq!(routes[0].id, "fixture-official");
                assert_eq!(routes[0].slug, "formalization");
                assert_eq!(routes[1].id, "fixture-custom");
                assert_eq!(routes[1].slug, "personal");
                route_checked = true;
                Err::<(), _>(KeyIssuerError::UnexpectedAuthority)
            },
        )
        .await;
    server.abort();
    assert!(route_checked);
    assert!(matches!(result, Err(KeyIssuerError::UnexpectedAuthority)));
}
