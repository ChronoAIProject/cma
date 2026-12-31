use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Request, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[path = "../../src/rest/trigger_button/tests.rs"]
mod button;

use super::trigger_assets_test_support::{Fixture, ORIGIN, OWNER, PLACEMENT_ID, PUBLIC_ID};
use cma_api_rest::rest::{trigger_assets_router, TriggerAssetsState};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    SubjectId,
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn intent_cookie() -> (String, String) {
    let name = format!("__Host-cma_entry_{PUBLIC_ID}");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let value = format!("{name}={now}.{PLACEMENT_ID}");
    (name, value)
}

#[tokio::test]
async fn malformed_first_named_intent_cookie_does_not_fall_back() {
    let fixture = Fixture::no_review();
    let (name, valid) = intent_cookie();
    for (first, second, accepted) in [
        (format!("{name}=not-a-timestamp"), valid.clone(), false),
        (valid.clone(), format!("{name}=not-a-timestamp"), true),
        (String::from("unrelated=value"), valid, true),
    ] {
        let response = fixture
            .router()
            .oneshot(
                Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                    .header(header::ORIGIN, ORIGIN)
                    .header(header::COOKIE, first)
                    .header(header::COOKIE, second)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(value["accepted"], accepted);
        assert_eq!(
            value["placement_id"].as_str(),
            accepted.then_some(PLACEMENT_ID)
        );
    }
}

#[tokio::test]
async fn trigger_navigation_respects_activation_and_owner_standing() {
    struct Standing(Result<bool, AccountDeletionError>);

    #[async_trait::async_trait]
    impl AccountStanding for Standing {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            assert_eq!(subject.as_str(), OWNER);
            self.0.clone()
        }
    }

    for (fixture, standing, activation, placement, status, age) in [
        (
            Fixture::no_review(),
            Ok(false),
            Some("?1"),
            PLACEMENT_ID,
            StatusCode::SEE_OTHER,
            600,
        ),
        (
            Fixture::no_review(),
            Ok(false),
            None,
            PLACEMENT_ID,
            StatusCode::SEE_OTHER,
            0,
        ),
        (
            Fixture::no_review(),
            Ok(true),
            Some("?1"),
            PLACEMENT_ID,
            StatusCode::NOT_FOUND,
            0,
        ),
        (
            Fixture::no_review(),
            Err(AccountDeletionError::Unavailable),
            Some("?1"),
            PLACEMENT_ID,
            StatusCode::NOT_FOUND,
            0,
        ),
        (
            Fixture::retired_trigger(),
            Ok(false),
            Some("?1"),
            PLACEMENT_ID,
            StatusCode::NOT_FOUND,
            0,
        ),
        (
            Fixture::retired_placement(),
            Ok(false),
            Some("?1"),
            PLACEMENT_ID,
            StatusCode::NOT_FOUND,
            0,
        ),
        (
            Fixture::no_review(),
            Ok(false),
            Some("?1"),
            "bad",
            StatusCode::NOT_FOUND,
            0,
        ),
    ] {
        let state = TriggerAssetsState::new(fixture.store.clone(), ORIGIN)
            .unwrap()
            .with_account_standing(Arc::new(Standing(standing)));
        let mut request = Request::get(format!(
            "/api/v1/triggers/public/{PUBLIC_ID}/open/{placement}"
        ))
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document");
        if let Some(value) = activation {
            request = request.header("sec-fetch-user", value);
        }
        let response = trigger_assets_router(state)
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains(&format!("; Max-Age={age};")));
    }
}

#[tokio::test]
async fn trigger_intent_consume_requires_same_origin() {
    let fixture = Fixture::no_review();
    let (_, valid) = intent_cookie();
    for (origin, site, status) in [
        (ORIGIN, "same-origin", StatusCode::OK),
        (
            "https://elsewhere.example",
            "same-origin",
            StatusCode::FORBIDDEN,
        ),
        (ORIGIN, "cross-site", StatusCode::FORBIDDEN),
    ] {
        let response = fixture
            .router()
            .oneshot(
                Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                    .header(header::ORIGIN, origin)
                    .header("sec-fetch-site", site)
                    .header(header::COOKIE, valid.as_str())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let bytes = to_bytes(response.into_body(), 2048).await.unwrap();
            let intent: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(intent["placement_id"], PLACEMENT_ID);
        }
    }
}
