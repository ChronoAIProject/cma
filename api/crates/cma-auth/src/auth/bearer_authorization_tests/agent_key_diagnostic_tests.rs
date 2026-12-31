use super::*;
use axum::{body::Body, http::Request, middleware};
use serde_json::Value;
use std::{io::Write, sync::Mutex, time::SystemTime};
use tower::ServiceExt;
use tracing::{instrument::WithSubscriber, Instrument};
use tracing_subscriber::{filter::filter_fn, fmt, layer::SubscriberExt, Layer};

const REQUEST_ID: &str = "synthetic-private-key-request";
const CALLER: &str = "synthetic-private-key-caller";
const SERVICE: &str = "synthetic-private-key-service";
const OWNER: &str = "synthetic-private-key-owner";
const OTHER_SERVICE: &str = "synthetic-private-other-service";
const EVENT: &str = "identity_verification_failure";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

async fn session(
    service_configured: bool,
    evidence: Value,
    diagnostics: bool,
) -> (Response, Vec<Value>) {
    let mut fixture = Fixture::new().await;
    if service_configured {
        Arc::get_mut(&mut fixture.auth)
            .unwrap()
            .agent_key_service_id = Some(SERVICE.into());
    }
    *fixture.control.introspection_body.write().await = Some(evidence);
    let app = crate::auth::router(fixture.auth.clone())
        .layer(middleware::from_fn_with_state(
            fixture.auth.clone(),
            crate::auth::attach_subject,
        ))
        .layer(middleware::from_fn(crate::diagnostic_request::scope));
    let key = format!("nyx_{}", uuid::Uuid::new_v4().simple());
    let request = Request::get("/auth/session")
        .header("authorization", format!("Bearer {key}"))
        .header("x-request-id", REQUEST_ID)
        .body(Body::empty())
        .unwrap();

    let json_log = Log::default();
    let text_log = Log::default();
    let json_writer = json_log.clone();
    let text_writer = text_log.clone();
    let enabled = filter_fn(move |metadata| {
        diagnostics || metadata.target() != crate::diagnostics::PROVIDER_IDENTITY_TARGET
    });
    let json_layer = fmt::layer()
        .json()
        .event_format(crate::diagnostic_format::json())
        .with_writer(move || json_writer.clone())
        .with_filter(enabled.clone());
    let text_layer = fmt::layer()
        .event_format(crate::diagnostic_format::text())
        .with_ansi(false)
        .with_writer(move || text_writer.clone())
        .with_filter(enabled);
    let subscriber = tracing_subscriber::registry()
        .with(json_layer)
        .with(text_layer);
    // Include this subscriber when a parallel test first registers a shared callsite.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let response = async {
        app.oneshot(request)
            .instrument(tracing::info_span!("fixture_request", private = CALLER))
            .await
            .unwrap()
    }
    .with_subscriber(subscriber)
    .await;

    assert_eq!(fixture.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture.control.introspection_calls.load(Ordering::SeqCst),
        usize::from(service_configured)
    );
    let json_log = json_log.text();
    let text_log = text_log.text();
    let events: Vec<Value> = json_log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| event["fields"]["event"] == EVENT)
        .collect();
    let text_events: Vec<_> = text_log
        .lines()
        .filter(|line| line.contains(EVENT))
        .collect();
    assert_eq!(text_events.len(), events.len());
    for (event, text) in events.iter().zip(text_events) {
        for private in [
            REQUEST_ID,
            CALLER,
            SERVICE,
            OWNER,
            OTHER_SERVICE,
            &key,
            "fixture-secret",
        ] {
            assert!(!event.to_string().contains(private));
            assert!(!text.contains(private));
        }
        assert!(event.get("span").is_none());
        assert!(event.get("spans").is_none());
    }
    (response, events)
}

fn assert_diagnostic(events: &[Value], stage: &str, reason: &str, disposition: &str) {
    assert_eq!(events.len(), 1, "expected one Key diagnostic for {reason}");
    let fields = &events[0]["fields"];
    assert_eq!(fields["endpoint"], "agent_key");
    assert_eq!(fields["stage"], stage);
    assert_eq!(fields["reason"], reason);
    assert_eq!(fields["disposition"], disposition);
    assert!(fields["status"].is_null());
    let hash = fields["request_hash"].as_str().unwrap();
    assert_eq!(hash.len(), 64);
    assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

fn key_evidence() -> Value {
    json!({
        "active": true, "sub": OWNER, "token_type": "api_key",
        "aud": SERVICE, "scope": "proxy", "permissions": ["cma:sandbox:use"]
    })
}

#[tokio::test]
async fn direct_key_with_no_service_reports_the_local_configuration_refusal() {
    let (response, events) = session(false, key_evidence(), true).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_diagnostic(
        &events,
        "configuration",
        "missing_configuration",
        "rejected",
    );
}

#[tokio::test]
async fn direct_key_distinguishes_inactive_from_invalid_provider_claims() {
    let mut wrong_audience = key_evidence();
    wrong_audience["aud"] = json!(OTHER_SERVICE);
    let mut missing_subject = key_evidence();
    missing_subject.as_object_mut().unwrap().remove("sub");
    for (evidence, status, reason, disposition) in [
        (
            json!({"active":false}),
            StatusCode::UNAUTHORIZED,
            "provider_inactive",
            "rejected",
        ),
        (
            wrong_audience,
            StatusCode::UNAUTHORIZED,
            "invalid_claims",
            "rejected",
        ),
        (
            json!({"active":"false"}),
            StatusCode::SERVICE_UNAVAILABLE,
            "invalid_claims",
            "unavailable",
        ),
        (
            json!({}),
            StatusCode::SERVICE_UNAVAILABLE,
            "invalid_claims",
            "unavailable",
        ),
        (
            missing_subject,
            StatusCode::SERVICE_UNAVAILABLE,
            "invalid_claims",
            "unavailable",
        ),
    ] {
        let (response, events) = session(true, evidence, true).await;
        assert_eq!(response.status(), status);
        assert_diagnostic(&events, "claims", reason, disposition);
    }
}

#[tokio::test]
async fn direct_key_diagnostics_follow_the_filter_and_leave_success_untouched() {
    for (configured, evidence) in [(false, key_evidence()), (true, json!({"active":false}))] {
        let (response, events) = session(configured, evidence, false).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(events.is_empty());
    }
    for expires in [false, true] {
        let mut evidence = key_evidence();
        if expires {
            let expiry = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                + Duration::from_secs(3600);
            evidence["exp"] = json!(expiry.as_secs());
        }
        let (response, events) = session(true, evidence, true).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["api_commands"],
            true
        );
        assert!(events.is_empty());
    }
}

#[tokio::test]
async fn management_key_keeps_its_own_permissions_and_uses_only_the_owners_login() {
    use crate::auth::persistence::{DurableSubjectTokens, SecretValue, SubjectAuthState};
    use layer2_core::{Authorization, Capability, SubjectId};
    let mut f = Fixture::new().await;
    Arc::get_mut(&mut f.auth).unwrap().agent_key_service_id = Some(SERVICE.into());
    let mut body = key_evidence();
    body["jti"] = json!("outside");
    body["sub"] = json!("fixture-owner");
    body["permissions"] = json!(["cma:bot:manage"]);
    *f.control.introspection_body.write().await = Some(body);
    let mut key = identity::request_for_bearer(&f.auth, format!("nyx_{}", uuid::Uuid::new_v4()))
        .await
        .unwrap()
        .unwrap();
    let route = Some("/api/v1/bots");
    let direct = key.approval_origin.clone();
    for (id, sha256) in [(Some("proxy".into()), None), (None, Some("a".repeat(64)))] {
        key.approval_origin =
            layer2_core::sandbox::agent_io::ApprovalOrigin::AgentKey { id, sha256 };
        assert!(!f
            .auth
            .authorize_bot_route(&mut key, "GET", route)
            .await
            .unwrap());
    }
    key.approval_origin = direct;
    assert!(f
        .auth
        .authorize_bot_route(&mut key, "GET", route)
        .await
        .unwrap());
    assert!(key.delegated_credential.is_none());
    assert!(!f
        .auth
        .authorize_bot_route(&mut key, "GET", Some("/api/v1/bots/connections"))
        .await
        .unwrap());
    let owner = uuid::Uuid::new_v4().to_string();
    f.auth
        .store
        .insert_subject(SubjectAuthState::new(
            SubjectId::new("fixture-owner"),
            Authorization::none(),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new(owner.clone()),
                refresh_token: Some(SecretValue::new(uuid::Uuid::new_v4().to_string())),
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        ))
        .await
        .unwrap();
    *f.control.introspection_body.write().await = Some(json!({
        "active":true,"sub":"fixture-owner","permissions":["cma:*"],
    }));
    assert!(f
        .auth
        .authorize_bot_route(&mut key, "POST", route)
        .await
        .unwrap());
    assert!(key.delegated_credential.as_deref() == Some(owner.as_str()));
    assert!(!key.authorization.allows(Capability::UseOwnSandboxes));
    key.authorization = Authorization::none();
    assert!(!f
        .auth
        .authorize_bot_route(&mut key, "POST", route)
        .await
        .unwrap());
}
