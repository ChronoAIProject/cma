use super::*;
use axum::http::{header, HeaderMap, HeaderValue};
use cma_am_auth::auth::service_authorization::{begin, RecoveryError};

async fn set_consent_refusal(f: &Fixture, reason: &str, status: StatusCode) {
    *f.peer.status.lock().await = status;
    *f.peer.consents.lock().await = json!({"error":"forbidden","error_code":1002,"details":{
        "reason":reason,"credential_type":"oauth_client","accepted":["user_session"]}});
}

async fn start(f: &Fixture) -> Result<axum::response::Response, RecoveryError> {
    let subject = SubjectId::new("owner");
    let cookie = f.auth.issue_browser_login(subject.clone()).await.unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://app.example"),
    );
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("cma_session={cookie}")).unwrap(),
    );
    begin(&f.auth, &headers, &subject, f.intent().required, "/").await
}

#[tokio::test]
async fn unsupported_consent_list_starts_exact_split_origin_incremental_authorization() {
    let f = Fixture::new().await;
    set_consent_refusal(&f, "credential_type_unsupported", StatusCode::FORBIDDEN).await;
    let account = f
        .authority()
        .account(&f.auth, &SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    assert!(account.management_credential_unsupported);
    assert_eq!(serde_json::to_value(account.status).unwrap(), "unknown");
    let result = start(&f).await.unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(result.into_body(), 4096)
        .await
        .unwrap();
    let reply: Value = serde_json::from_slice(&bytes).unwrap();
    let url = Url::parse(reply["hosted_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("login.identity.example"));
    let pairs = url.query_pairs().collect::<Vec<_>>();
    for (key, value) in [
        ("scope", "proxy"),
        ("service_access_mode", "incremental"),
        ("include_granted_scopes", "true"),
        (
            "redirect_uri",
            "https://app.example/auth/service-authorization/callback",
        ),
        ("code_challenge_method", "S256"),
    ] {
        assert!(pairs
            .iter()
            .any(|(name, actual)| name == key && actual == value));
    }
    let ids = pairs
        .iter()
        .filter(|(name, _)| name == "requested_service_ids")
        .map(|(_, id)| id.as_ref())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids, [DRIVE, GITHUB].into());
    assert!(f.peer.exchange.lock().await.is_empty());
}

#[tokio::test]
async fn other_consent_errors_block_before_authorization() {
    let f = Fixture::new().await;
    for (reason, status) in [
        ("access_denied", StatusCode::FORBIDDEN),
        (
            "credential_type_unsupported",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        set_consent_refusal(&f, reason, status).await;
        let error = start(&f).await.unwrap_err();
        assert!(matches!(error, RecoveryError::Unknown));
        assert!(f.peer.exchange.lock().await.is_empty());
    }
}

#[tokio::test]
async fn incremental_callback_honours_only_ids_on_the_verified_exchanged_token() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    let f = Fixture::new().await;
    set_consent_refusal(&f, "credential_type_unsupported", StatusCode::FORBIDDEN).await;
    f.peer.identity.lock().await["scope"] = json!("openid proxy");
    f.peer.identity.lock().await["resource"] = json!([
        service(DRIVE, "api-drive")["resource_uri"],
        service(GITHUB, "api-github")["resource_uri"],
    ]);
    let mut intent = f.intent();
    intent.requested = intent.required.clone();
    let original = f.store.subject(&intent.subject).await.unwrap().unwrap();
    for (ids, missing) in [
        (vec![DRIVE], [ServiceId::new("api-github")].into()),
        (vec![DRIVE, GITHUB], std::collections::BTreeSet::new()),
    ] {
        let claims = URL_SAFE_NO_PAD.encode(json!({"allowed_service_ids": ids}).to_string());
        *f.peer.exchanged_access.lock().await = format!("synthetic.{claims}.signature");
        let verified = f
            .authority()
            .redeem(
                &f.auth,
                &intent,
                "fixture-code",
                &SecretValue::new("fixture-verifier".into()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(verified.missing, missing);
    }
    let retained = f.store.subject(&intent.subject).await.unwrap().unwrap();
    assert_eq!(retained.tokens, original.tokens);
    assert_eq!(retained.incarnation, original.incarnation);
}
