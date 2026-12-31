use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    middleware,
    routing::{get, post},
    Json, Router,
};
use layer1_public::rest::admin::runtime_switches::{
    VerifiedRuntimeSwitchReader, PROJECTION_PATH, READ_PERMISSION,
};
use serde_json::json;
use tower::ServiceExt;

use super::*;
use crate::auth::{attach_subject, ProviderMetadata};

const SUBJECT: &str = "fixture-gateway";
const AUDIENCE: &str = "https://fixture.example.test/runtime-policy";

#[tokio::test]
async fn projection_requires_the_bound_service_audience_and_current_narrow_permission() {
    let allowed = Arc::new(AtomicBool::new(true));
    let permission = allowed.clone();
    let provider = Router::new()
        .route("/userinfo", get(|| async { Json(json!({"sub":SUBJECT})) }))
        .route("/introspect", post(move || {
            let permission = permission.clone();
            async move {
                let exp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 300;
                let list = if permission.load(Ordering::SeqCst) { vec![READ_PERMISSION] } else { vec![] };
                Json(json!({"sub":SUBJECT,"active":true,"token_type":"access","exp":exp,"permissions":list}))
            }
        }));
    let local = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", local.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(local, provider).await.unwrap() });
    let auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: base.clone(),
            public_url: "https://fixture.example.test".into(),
            client_id: "fixture-client".into(),
            client_secret: "synthetic".into(),
        },
        None,
    )
    .with_runtime_switch_reader(SubjectId::new(SUBJECT), AUDIENCE.into());
    *auth.metadata.write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/token"),
        userinfo_endpoint: Some(format!("{base}/userinfo")),
        introspection_endpoint: Some(format!("{base}/introspect")),
    });
    let router = Router::new()
        .route(
            PROJECTION_PATH,
            get(
                |marker: Option<axum::Extension<VerifiedRuntimeSwitchReader>>| async move {
                    assert!(marker.is_some());
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .layer(middleware::from_fn_with_state(auth, attach_subject));
    let claim = json!({"sub":SUBJECT,"aud":AUDIENCE,"sa":true,"token_type":"access"});
    let send = |claim: Value| {
        let token = format!(
            "e30.{}.fixture",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claim.to_string())
        );
        router.clone().oneshot(
            Request::builder()
                .uri(PROJECTION_PATH)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert_eq!(
        send(claim.clone()).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    let mut matching_list = claim.clone();
    matching_list["aud"] = json!(["different", AUDIENCE]);
    assert_eq!(
        send(matching_list).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    for (name, value, status) in [
        ("aud", json!("wrong"), StatusCode::FORBIDDEN),
        ("aud", json!([AUDIENCE, false]), StatusCode::FORBIDDEN),
        ("aud", json!([]), StatusCode::FORBIDDEN),
        ("sub", json!("other-service"), StatusCode::FORBIDDEN),
        ("sa", json!(false), StatusCode::UNAUTHORIZED),
        ("delegated", json!(true), StatusCode::UNAUTHORIZED),
        (
            "api_key_id",
            json!("fixture-identifier"),
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let mut bad = claim.clone();
        bad[name] = value;
        let refusal = send(bad).await.unwrap();
        assert_eq!(refusal.status(), status);
        assert_eq!(
            refusal.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
    }
    allowed.store(false, Ordering::SeqCst);
    assert_eq!(send(claim).await.unwrap().status(), StatusCode::FORBIDDEN);
    server.abort();
}
