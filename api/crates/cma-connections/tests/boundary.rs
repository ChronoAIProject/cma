#[path = "boundary/runtime_subscription.rs"]
mod runtime_subscription;

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime},
};

use axum::{
    body::{to_bytes, Body},
    extract::{rejection::ExtensionRejection, FromRequestParts},
    http::{header, request::Parts, Request, StatusCode},
    Extension, Router,
};
#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection_fixture;

use cma_auth::auth::{test_support::contract_auth, AuthState};
use cma_connections::{
    router,
    subscription_store::{
        DeviceLogin, PendingLogin, RefreshLease, SubscriptionRecord, SubscriptionStore,
    },
    BrowserConnections, CodexSubscriptions, ConnectionError, ConnectionPrerequisite,
    ConnectionTarget, ConnectionTargets, ConsentCaller, SubscriptionError, SubscriptionTokens,
};
use layer2_core::{
    resource_access::CredentialSource,
    trigger_domain::{
        BrokerHandoff, BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionError,
        ServiceConnectionMetadata, ServiceConnectionMode, ServiceRequirement,
        ServiceRequirementState,
    },
    Authorization, Caller, Capability, ServiceId, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Store(Mutex<SubscriptionRecord>);

#[async_trait::async_trait]
impl SubscriptionStore for Store {
    async fn get(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
        let record = self.0.lock().unwrap();
        Ok((&record.owner == owner).then(|| record.clone()))
    }

    async fn insert(&self, _: SubscriptionRecord) -> Result<bool, SubscriptionError> {
        panic!("this fixture is already enrolled")
    }

    async fn replace(
        &self,
        expected: &SubscriptionRecord,
        next: SubscriptionRecord,
    ) -> Result<bool, SubscriptionError> {
        let mut record = self.0.lock().unwrap();
        assert_eq!(expected.owner, record.owner);
        assert_eq!(expected.revision, record.revision);
        assert_eq!(next.revision, record.revision + 1);
        *record = next;
        Ok(true)
    }
}

fn subscription() -> (Arc<CodexSubscriptions>, Arc<Store>, SubjectId) {
    let owner = SubjectId::new("owner");
    let mut record = SubscriptionRecord::empty(owner.clone());
    let now = SystemTime::now();
    record.pending = Some(PendingLogin {
        intent: "00000000-0000-4000-8000-000000000001".into(),
        device: DeviceLogin {
            login_id: "native-device".into(),
            verification_url: "https://login.example.test/device".into(),
            user_code: "EXAM-PLE1".into(),
        },
        expires_at: now + Duration::from_secs(600),
        heartbeat_at: now,
        worker: "fixture-worker".into(),
        state: BrokerHandoffState::Pending,
    });
    let store = Arc::new(Store(Mutex::new(record)));
    (CodexSubscriptions::new(store.clone()), store, owner)
}

struct NoOutsideKeys;

#[async_trait::async_trait]
impl layer1_public::rest::SubscriptionKeyStore for NoOutsideKeys {
    async fn outside_sandboxes(&self, _: &SubjectId, _: &str, _: &str) -> bool {
        false
    }
}

struct Targets {
    reads: AtomicUsize,
    refuse: bool,
}

#[async_trait::async_trait]
impl ConnectionTargets for Targets {
    async fn services(
        &self,
        _: &Caller,
        _: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.refuse {
            return Err(ConnectionError::NotFound);
        }
        Ok(["api-example", "cma:codex-subscription"]
            .map(ServiceId::new)
            .to_vec())
    }
}

struct Broker {
    creates: AtomicUsize,
    descriptions: AtomicUsize,
    hosted_url: &'static str,
    requirements_override: Option<Vec<ServiceRequirement>>,
}

#[async_trait::async_trait]
impl ServiceConnectionBroker for Broker {
    async fn requirements(
        &self,
        _: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        if let Some(requirements) = &self.requirements_override {
            return Ok(requirements.clone());
        }
        Ok(services
            .iter()
            .map(|service| ServiceRequirement {
                service: service.clone(),
                state: ServiceRequirementState::Satisfied,
            })
            .collect())
    }

    async fn describe_services(
        &self,
        _: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionError> {
        self.descriptions.fetch_add(1, Ordering::SeqCst);
        Ok(services
            .iter()
            .map(|service| ServiceConnectionMetadata {
                service: service.clone(),
                display_name: Some("Example service".into()),
                connection_mode: ServiceConnectionMode::Hosted,
                setup_url: None,
            })
            .collect())
    }

    async fn create_handoff(
        &self,
        _: &SubjectId,
        _: &ServiceId,
        _: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        self.creates.fetch_add(1, Ordering::SeqCst);
        Ok(BrokerHandoff {
            external_id: "fixture".into(),
            hosted_url: self.hosted_url.into(),
            expires_at: "2026-02-03T04:05:06Z".into(),
        })
    }

    async fn handoff_state(
        &self,
        _: &SubjectId,
        _: &str,
        _: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        Ok(BrokerHandoffState::Pending)
    }
}

#[tokio::test]
async fn prerequisite_reports_only_missing_services_in_provider_order() {
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, SandboxCredentialPrerequisite,
        SandboxCredentialPrerequisiteError, SandboxPolicy,
    };

    let owner = SubjectId::new("owner");
    let expected = ["api-first", "api-ready", "api-second"].map(ServiceId::new);
    let row = |service, state| ServiceRequirement {
        service: ServiceId::new(service),
        state,
    };
    let first = row("api-second", ServiceRequirementState::Inactive);
    let ready = row("api-ready", ServiceRequirementState::Satisfied);
    let last = row("api-first", ServiceRequirementState::Missing);
    let policy = Arc::new(SandboxPolicy::default());
    let identity = Arc::new(FixedSandboxCredentialPrerequisite::Ready);
    let prerequisite = |requirements| {
        ConnectionPrerequisite::new(
            identity.clone(),
            Arc::new(Broker {
                creates: AtomicUsize::new(0),
                descriptions: AtomicUsize::new(0),
                hosted_url: "https://login.example.test/connect",
                requirements_override: Some(requirements),
            }),
            policy.clone(),
        )
    };
    assert_eq!(
        prerequisite(vec![first.clone(), ready.clone(), last])
            .check_services(&owner, &expected)
            .await,
        Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
            services: vec![ServiceId::new("api-second"), ServiceId::new("api-first")],
        })
    );
    assert_eq!(
        prerequisite(vec![first.clone(), ready, first])
            .check_services(&owner, &expected)
            .await,
        Err(SandboxCredentialPrerequisiteError::Unavailable(
            "required connections could not be verified".into(),
        ))
    );
    let twice = [ServiceId::new("api-ready"), ServiceId::new("api-ready")];
    let ready = row("api-ready", ServiceRequirementState::Satisfied);
    assert_eq!(
        prerequisite(vec![ready.clone()])
            .check_services(&owner, &twice)
            .await,
        Ok(())
    );
    for rows in [
        vec![],
        vec![ready.clone(), ready],
        vec![row("api-foreign", ServiceRequirementState::Satisfied)],
    ] {
        assert_eq!(
            prerequisite(rows).check_services(&owner, &twice).await,
            Err(SandboxCredentialPrerequisiteError::Unavailable(
                "required connections could not be verified".into(),
            ))
        );
    }
}

#[derive(Clone)]
struct FixtureCaller(ConsentCaller);

impl<S: Send + Sync> FromRequestParts<S> for FixtureCaller {
    type Rejection = ExtensionRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Extension::<Self>::from_request_parts(parts, state)
            .await
            .map(|Extension(value)| value)
    }
}

impl From<FixtureCaller> for Caller {
    fn from(value: FixtureCaller) -> Self {
        value.0.caller
    }
}

impl From<FixtureCaller> for ConsentCaller {
    fn from(value: FixtureCaller) -> Self {
        value.0
    }
}

fn fixture(
    auth: Arc<AuthState>,
    refuse: bool,
    hosted_url: &'static str,
) -> (Router, Arc<Targets>, Arc<Broker>) {
    let (subscriptions, _, _) = subscription();
    let targets = Arc::new(Targets {
        reads: 0.into(),
        refuse,
    });
    let broker = Arc::new(Broker {
        creates: 0.into(),
        descriptions: 0.into(),
        hosted_url,
        requirements_override: None,
    });
    let browser = BrowserConnections::new(
        targets.clone(),
        Arc::new(NoOutsideKeys),
        broker.clone(),
        subscriptions,
        None,
        false,
        false,
    );
    (
        router::<FixtureCaller, FixtureCaller>(browser, auth),
        targets,
        broker,
    )
}

fn request(path: &str, body: Value) -> Request<Body> {
    Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(FixtureCaller(ConsentCaller {
            caller: Caller::new(SubjectId::new("owner"), Authorization::none()),
            credential_source: CredentialSource::Retained,
            session_owner: Some(SubjectId::new("owner")),
            credential: None,
        }))
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn start_refusals_keep_wire_problem_and_provider_order() {
    const INTENT: &str = "00000000-0000-4000-8000-000000000001";
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    );
    let (router, targets, broker) = fixture(auth, false, "http://login.example.test/device");
    let target = json!({"type":"agent","id":"fixture"});
    for (intent, force, status, problem, reads, creates) in [
        ("invalid", false, 422, "invalid_connection_request", 0, 0),
        (INTENT, true, 422, "invalid_connection_request", 1, 0),
        (INTENT, false, 503, "connection_unavailable", 2, 1),
    ] {
        let response = router
            .clone()
            .oneshot(request(
                "/auth/connections/start",
                json!({"target":target,"service_id":"api-example","intent_id":intent,"force":force}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let detail = if status == 422 {
            "This service is not required by the selected sandbox."
        } else {
            "The connection could not be verified. Please try again."
        };
        assert_eq!(
            body,
            json!({
                "type":format!("https://spec.chrono-ai.fun/cma/1.0/problems/{problem}"),
                "title":"Connection could not continue",
                "status":status,
                "code":problem,
                "detail":detail,
            })
        );
        assert_eq!(targets.reads.load(Ordering::SeqCst), reads);
        assert_eq!(broker.creates.load(Ordering::SeqCst), creates);
    }
    for url in [
        "https://user@login.example.test/device",
        "https://user:password@login.example.test/device",
    ] {
        let auth = contract_auth(
            http_projection_fixture::PROJECTION,
            "https://provider.example.test",
        );
        let (router, targets, broker) = fixture(auth, false, url);
        let response = router
            .oneshot(request(
                "/auth/connections/start",
                json!({"target":target,"service_id":"api-example","intent_id":INTENT}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(targets.reads.load(Ordering::SeqCst), 1);
        assert_eq!(broker.creates.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn consent_checks_exact_owner_and_catalog_capability_before_target_reads() {
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    )
    .with_service_authorization(true, None);
    let (router, targets, _) = fixture(auth.clone(), true, "https://login.example.test/device");
    for (target, purpose, capability, authority, status, reads) in [
        ("agent", None, true, "other", StatusCode::FORBIDDEN, 0),
        ("agent", None, true, "owner ", StatusCode::FORBIDDEN, 0),
        (
            "sandbox",
            Some("skill_catalog"),
            true,
            "owner",
            StatusCode::FORBIDDEN,
            0,
        ),
        (
            "agent",
            Some("skill_catalog"),
            false,
            "owner",
            StatusCode::FORBIDDEN,
            0,
        ),
        (
            "agent",
            Some("skill_catalog"),
            true,
            "owner",
            StatusCode::NOT_FOUND,
            1,
        ),
        ("sandbox", None, false, "owner", StatusCode::NOT_FOUND, 2),
    ] {
        let authorization = if capability {
            Authorization::new([Capability::UseOwnSandboxes])
        } else {
            Authorization::none()
        };
        let mut request = request(
            "/auth/service-authorization/start",
            json!({"target":{"type":target,"id":"fixture"},"return_to":"/agents","purpose":purpose}),
        );
        request
            .headers_mut()
            .insert(header::ORIGIN, "https://cma.example.test".parse().unwrap());
        request
            .extensions_mut()
            .insert(FixtureCaller(ConsentCaller {
                caller: Caller::new(SubjectId::new("owner"), authorization),
                credential_source: CredentialSource::Retained,
                session_owner: Some(SubjectId::new(authority)),
                credential: None,
            }));
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(targets.reads.load(Ordering::SeqCst), reads);
    }
}

#[tokio::test]
async fn browser_confirmation_keeps_exact_form_prefix() {
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    )
    .with_service_authorization(true, None);
    let (router, targets, _) = fixture(auth, true, "https://login.example.test/device");

    for (content_type, expected) in [
        (Some("application/x-www-form-urlencoded"), StatusCode::BAD_REQUEST),
        (Some("application/x-www-form-urlencoded; charset=utf-8"), StatusCode::BAD_REQUEST),
        (Some("Application/x-www-form-urlencoded"), StatusCode::UNSUPPORTED_MEDIA_TYPE),
        (Some("application/x-www-form-urlencode"), StatusCode::UNSUPPORTED_MEDIA_TYPE),
        (None, StatusCode::UNSUPPORTED_MEDIA_TYPE),
    ] {
        let mut request = Request::post("/auth/service-authorization/start?unknown=1")
            .header(header::ORIGIN, "https://cma.example.test")
            .extension(FixtureCaller(ConsentCaller {
                caller: Caller::new(SubjectId::new("owner"), Authorization::none()),
                credential_source: CredentialSource::Retained,
                session_owner: Some(SubjectId::new("owner")),
                credential: None,
            }));
        if let Some(content_type) = content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from("confirm=true")).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{content_type:?}");
    }
    assert_eq!(targets.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn owner_review_page_refuses_in_order_before_reading_the_target() {
    use layer1_public::DelegatedCredential;

    let caller = || {
        FixtureCaller(ConsentCaller {
            caller: Caller::new(
                SubjectId::new("owner"),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            credential_source: CredentialSource::Retained,
            session_owner: Some(SubjectId::new("owner")),
            credential: Some(DelegatedCredential::new("synthetic-browser-proof".into())),
        })
    };
    let path = "/auth/service-authorization/start";
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    );
    let (off, targets, _) = fixture(auth, true, "https://login.example.test/device");
    let request = Request::get(path).body(Body::empty()).unwrap();
    assert_eq!(
        off.oneshot(request).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(targets.reads.load(Ordering::SeqCst), 0);

    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    )
    .with_service_authorization(true, None);
    let (on, targets, _) = fixture(auth, true, "https://login.example.test/device");
    let request = Request::get(path).body(Body::empty()).unwrap();
    assert_eq!(
        on.clone().oneshot(request).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let request = Request::get(path)
        .extension(caller())
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        on.clone().oneshot(request).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    let valid_query = format!(
        "{path}?target=%7B%22type%22%3A%22agent%22%2C%22id%22%3A%22fixture%22%7D&scope={}",
        "a".repeat(64)
    );
    for (header, retained, session, capability, credential) in [
        (true, true, "owner", true, true),
        (false, false, "owner", true, true),
        (false, true, "foreign", true, true),
        (false, true, "owner", false, true),
        (false, true, "owner", true, false),
    ] {
        let mut fixture = caller();
        if !retained {
            fixture.0.credential_source = CredentialSource::Binding;
        }
        fixture.0.session_owner = Some(SubjectId::new(session));
        if !capability {
            fixture.0.caller.authorization = Authorization::none();
        }
        if !credential {
            fixture.0.credential = None;
        }
        let mut request = Request::get(&valid_query).extension(fixture);
        if header {
            request = request.header(header::AUTHORIZATION, "Bearer synthetic");
        }
        let response = on
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(targets.reads.load(Ordering::SeqCst), 0);
    }
    let request = Request::get(valid_query)
        .extension(caller())
        .body(Body::empty())
        .unwrap();
    let response = on.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = to_bytes(response.into_body(), 8192).await.unwrap();
    let problem: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        problem["detail"],
        "Ask the owner to check the selected target and their access in CMA, then request a new link."
    );
    assert_eq!(targets.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn subscription_status_and_cancel_keep_terminal_and_foreign_intents() {
    const INTENT: &str = "00000000-0000-4000-8000-000000000001";
    let (subscriptions, store, owner) = subscription();
    assert_eq!(
        subscriptions.status(&owner, INTENT).await.unwrap().state,
        BrokerHandoffState::Pending
    );
    {
        let mut record = store.0.lock().unwrap();
        record.pending.as_mut().unwrap().heartbeat_at = SystemTime::UNIX_EPOCH;
    }
    assert_eq!(
        subscriptions.status(&owner, INTENT).await.unwrap().state,
        BrokerHandoffState::Failed
    );
    {
        let mut record = store.0.lock().unwrap();
        record.pending.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    }
    assert_eq!(
        subscriptions.status(&owner, INTENT).await.unwrap().state,
        BrokerHandoffState::Expired
    );
    assert_eq!(
        subscriptions.cancel(&owner, "wrong").await,
        Err(SubscriptionError::Changed)
    );
    assert_eq!(
        subscriptions.cancel(&owner, INTENT).await,
        Err(SubscriptionError::Expired)
    );
    assert_eq!(store.0.lock().unwrap().revision, 1);
    let deadline = SystemTime::now() + Duration::from_secs(600);
    let incarnation;
    {
        let mut record = store.0.lock().unwrap();
        incarnation = record.incarnation.clone();
        record.pending.as_mut().unwrap().expires_at = deadline;
        record.cache = Some(cma_auth::SecretValue::new("existing-cache".into()));
        record.refresh_lease = Some(RefreshLease {
            holder: "existing-refresh".into(),
            expires_at: SystemTime::UNIX_EPOCH,
        });
    }
    subscriptions.cancel(&owner, INTENT).await.unwrap();
    {
        let record = store.0.lock().unwrap();
        assert_eq!(record.owner, owner);
        assert_eq!(record.incarnation, incarnation);
        let login = record.pending.as_ref().unwrap();
        assert_eq!(login.intent, INTENT);
        assert_eq!(login.device.login_id, "native-device");
        assert_eq!(
            login.device.verification_url,
            "https://login.example.test/device"
        );
        assert_eq!(login.device.user_code, "EXAM-PLE1");
        assert_eq!(login.expires_at, deadline);
        assert_eq!(login.worker, "fixture-worker");
        assert!(login.heartbeat_at > SystemTime::UNIX_EPOCH);
        assert_eq!(record.cache.as_ref().unwrap().expose(), "existing-cache");
        let lease = record.refresh_lease.as_ref().unwrap();
        assert_eq!(lease.holder, "existing-refresh");
        assert_eq!(lease.expires_at, SystemTime::UNIX_EPOCH);
    }
    assert_eq!(
        subscriptions.status(&owner, INTENT).await.unwrap().state,
        BrokerHandoffState::Cancelled
    );
    assert_eq!(
        subscriptions.cancel(&owner, INTENT).await,
        Err(SubscriptionError::Changed)
    );
    assert_eq!(store.0.lock().unwrap().revision, 2);
    assert_eq!(
        subscriptions.status(&owner, "wrong").await.unwrap_err(),
        SubscriptionError::Changed
    );
    assert_eq!(
        subscriptions.start(&owner, INTENT).await.unwrap().state,
        BrokerHandoffState::Cancelled
    );
    assert_eq!(store.0.lock().unwrap().revision, 2);
    for invalid in ["", "line\nbreak", &"a".repeat(257)] {
        assert_eq!(
            subscriptions.start(&owner, invalid).await.unwrap_err(),
            SubscriptionError::Changed
        );
    }
}

#[test]
fn token_expiry_requires_strict_two_minute_margin() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(60);
    for (remaining, usable) in [
        (Duration::ZERO, false),
        (Duration::from_secs(120), false),
        (Duration::from_secs(120) + Duration::from_nanos(1), true),
    ] {
        let token = SubscriptionTokens {
            access_token: cma_auth::SecretValue::new("fixture".into()),
            account_id: "fixture".into(),
            plan_type: None,
            expires_at: now + remaining,
        };
        assert_eq!(token.usable_at(now), usable);
    }
}

#[tokio::test]
async fn ready_agent_and_active_handoff_have_distinct_provider_reads() {
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    );
    let (router, _, broker) = fixture(auth, false, "https://login.example.test/device");
    for (active, ready, descriptions) in [
        (None, true, 0),
        (
            Some(json!({
                "service_id":"cma:codex-subscription",
                "intent_id":"00000000-0000-4000-8000-000000000001"
            })),
            false,
            1,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(request(
                "/auth/connections/check",
                json!({"target":{"type":"agent","id":"fixture"},"active":active}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
        assert_eq!(body["owner"], "owner");
        assert_eq!(body["ready"], ready);
        let connection_mode = if ready { "unknown" } else { "hosted" };
        assert_eq!(
            body["services"],
            json!([
                {
                    "service": "api-example",
                    "display_name": if ready { "Required NyxID service" } else { "Example service" },
                    "kind": "nyxid",
                    "state": "satisfied",
                    "connection_mode": connection_mode,
                },
                {
                    "service": "cma:codex-subscription",
                    "display_name": "My Codex subscription",
                    "kind": "codex",
                    "state": if ready { "satisfied" } else { "missing" },
                    "connection_mode": connection_mode,
                },
            ])
        );
        if ready {
            assert!(body.get("active_state").is_none());
        } else {
            assert_eq!(body["active_state"], "pending");
        }
        assert_eq!(broker.descriptions.load(Ordering::SeqCst), descriptions);
    }
}

#[tokio::test]
async fn saturated_subscription_revision_matches_the_compiler_overflow_policy() {
    const INTENT: &str = "00000000-0000-4000-8000-000000000001";
    let (subscriptions, store, owner) = subscription();
    store.0.lock().unwrap().revision = u64::MAX;
    let original = std::panic::catch_unwind(|| std::hint::black_box(u64::MAX) + 1);
    let cancelled = tokio::spawn(async move { subscriptions.cancel(&owner, INTENT).await }).await;

    match original {
        Ok(next) => {
            assert_eq!(cancelled.unwrap(), Ok(()));
            assert_eq!(store.0.lock().unwrap().revision, next);
        }
        Err(_) => {
            assert!(cancelled.unwrap_err().is_panic());
            assert_eq!(store.0.lock().unwrap().revision, u64::MAX);
        }
    }
}

#[tokio::test]
async fn missing_subscription_cache_refuses_refresh_before_a_store_write() {
    let (subscriptions, store, owner) = subscription();
    assert!(matches!(
        subscriptions.tokens(&owner, false, None).await,
        Err(SubscriptionError::SignInRequired)
    ));
    assert_eq!(store.0.lock().unwrap().revision, 1);
}
