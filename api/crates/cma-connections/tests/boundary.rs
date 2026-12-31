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
#[path = "boundary/prerequisite.rs"]
mod prerequisite;

#[path = "boundary/runtime_subscription.rs"]
mod runtime_subscription;

#[path = "../src/http_projection_fixture.rs"]
mod http_projection_fixture;

use cma_auth::auth::{test_support::contract_auth, AuthState};
use cma_connections::{
    github::{
        GitHubAssessment, GitHubConnectionFact, GitHubConnectionSource, GitHubConnectionState,
        GitHubInventoryFacts, GitHubInventoryStatus, GitHubRepositoryNeed,
        GitHubResourceCheckStatus, GitHubScopeStatus, RepositoryAccess, RepositoryInventory,
        RepositoryScopeEvidence, RepositoryScopeStatus,
    },
    router,
    subscription_store::{
        DeviceLogin, PendingLogin, RefreshLease, SubscriptionRecord, SubscriptionStore,
    },
    BrowserConnections, CodexSubscriptions, ConnectionError, ConnectionPrerequisite,
    ConnectionTarget, ConnectionTargets, ConsentCaller, SubscriptionError, SubscriptionTokens,
};
use cma_types::{
    resource_access::CredentialSource, Authorization, BrokerHandoffState, Caller, Capability,
    ServiceId, SubjectId,
};
use layer2_core::trigger_domain::{
    BrokerHandoff, ServiceConnectionBroker, ServiceConnectionError, ServiceConnectionMetadata,
    ServiceConnectionMode, ServiceRequirement, ServiceRequirementState,
};
use serde_json::{json, value::RawValue, Value};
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

#[tokio::test]
async fn missing_or_foreign_record_is_rejected_before_native_refresh() {
    struct Readback(Result<Option<SubscriptionRecord>, SubscriptionError>);

    #[async_trait::async_trait]
    impl SubscriptionStore for Readback {
        async fn get(
            &self,
            _: &SubjectId,
        ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
            self.0.clone()
        }

        async fn insert(&self, _: SubscriptionRecord) -> Result<bool, SubscriptionError> {
            panic!("readback must finish before writes")
        }

        async fn replace(
            &self,
            _: &SubscriptionRecord,
            _: SubscriptionRecord,
        ) -> Result<bool, SubscriptionError> {
            panic!("readback must finish before writes")
        }
    }

    let owner = SubjectId::new("owner");
    let foreign = SubscriptionRecord::empty(SubjectId::new("foreign"));
    for (read, expected) in [
        (Ok(None), SubscriptionError::SignInRequired),
        (Ok(Some(foreign)), SubscriptionError::SignInRequired),
        (
            Err(SubscriptionError::Unavailable),
            SubscriptionError::Unavailable,
        ),
    ] {
        let subscriptions = CodexSubscriptions::new(Arc::new(Readback(read)));
        assert_eq!(
            subscriptions
                .status(&owner, "unknown-login")
                .await
                .unwrap_err(),
            expected,
        );
    }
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
    use cma_connections::ConnectionIdentityPrerequisite;
    use layer2_core::sandbox::SandboxCredentialPrerequisiteError;

    struct ReadyIdentity;

    #[async_trait::async_trait]
    impl ConnectionIdentityPrerequisite for ReadyIdentity {
        async fn check_identity(
            &self,
            _: &SubjectId,
        ) -> Result<(), SandboxCredentialPrerequisiteError> {
            Ok(())
        }
    }

    let owner = SubjectId::new("owner");
    let expected = ["api-first", "api-ready", "api-second"].map(ServiceId::new);
    let row = |service, state| ServiceRequirement {
        service: ServiceId::new(service),
        state,
    };
    let first = row("api-second", ServiceRequirementState::Inactive);
    let ready = row("api-ready", ServiceRequirementState::Satisfied);
    let last = row("api-first", ServiceRequirementState::Missing);
    let identity = Arc::new(ReadyIdentity);
    let prerequisite = |requirements| {
        ConnectionPrerequisite::new(
            identity.clone(),
            Arc::new(Broker {
                creates: AtomicUsize::new(0),
                descriptions: AtomicUsize::new(0),
                hosted_url: "https://login.example.test/connect",
                requirements_override: Some(requirements),
            }),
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

#[test]
fn connection_targets_keep_their_tags_and_reject_unknown_fields() {
    for wire in [
        json!({"type":"sandbox_profile","profile":{"id":"fixture","revision":4}}),
        json!({"type":"sandbox","id":"fixture"}),
        json!({"type":"workspace","id":"fixture"}),
        json!({"type":"agent","id":"fixture"}),
        json!({"type":"agent_access_request","id":"fixture"}),
        json!({"type":"agent_service_access","id":"fixture","services":["api-github"]}),
        json!({"type":"launch","id":"fixture"}),
    ] {
        let target = serde_json::from_value::<ConnectionTarget>(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(target).unwrap(), wire);
        let mut unknown = wire;
        unknown["unexpected"] = json!(true);
        assert!(serde_json::from_value::<ConnectionTarget>(unknown).is_err());
    }
}

struct RepositoryFixture;

#[async_trait::async_trait]
impl ConnectionTargets for RepositoryFixture {
    async fn services(
        &self,
        caller: &Caller,
        _: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        assert_eq!(caller.subject.as_str(), "owner");
        Ok(vec![ServiceId::new("api-github")])
    }
}

#[async_trait::async_trait]
impl RepositoryAccess for RepositoryFixture {
    async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> Option<Box<dyn RepositoryInventory>> {
        assert_eq!(owner.as_str(), "owner");
        assert!(!observe_accounts);
        Some(Box::new(Self))
    }

    async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: GitHubRepositoryNeed,
    ) -> Box<dyn RepositoryScopeEvidence> {
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(connection_id, "chosen");
        Box::new(RepositoryEvidence(need))
    }
}

impl RepositoryInventory for RepositoryFixture {
    fn report(&self) -> Box<RawValue> {
        RawValue::from_string(r#"{"connections":["chosen"]}"#.to_owned()).unwrap()
    }

    fn manage_url(&self) -> &str {
        "https://provider.example.test/keys"
    }

    fn facts(&self, _: &SubjectId, _: &str) -> GitHubInventoryFacts {
        GitHubInventoryFacts {
            status: GitHubInventoryStatus::Complete,
            connections: vec![GitHubConnectionFact {
                id: "chosen".into(),
                label: "Fixture".into(),
                state: GitHubConnectionState::Active,
                checked_at: "2026-02-03T04:05:06Z".into(),
                account: None,
                source: GitHubConnectionSource::Personal,
                reported_scopes: None,
                observed_scopes: Some(Vec::new()),
                manage_url: None,
            }],
        }
    }

    fn scope_check(&self, _: GitHubRepositoryNeed) -> Box<dyn RepositoryScopeEvidence> {
        panic!("an exact operation must not check the default connection")
    }
}

struct RepositoryEvidence(GitHubRepositoryNeed);

impl RepositoryScopeEvidence for RepositoryEvidence {
    fn status(&self) -> RepositoryScopeStatus {
        RepositoryScopeStatus::NeedsConnection
    }

    fn report(&self, operation: GitHubRepositoryNeed) -> Box<RawValue> {
        assert_eq!(operation, self.0);
        serde_json::value::to_raw_value(&json!({"status":"insufficient_scope"})).unwrap()
    }

    fn assessment(
        &self,
        connection_id: &str,
        operation: GitHubRepositoryNeed,
        checked_at: String,
    ) -> Option<GitHubAssessment> {
        assert_eq!(operation, self.0);
        Some(GitHubAssessment {
            connection_id: connection_id.to_owned(),
            operation,
            scope_status: GitHubScopeStatus::Insufficient,
            missing_capabilities: vec![operation],
            accepted_scope_sets: vec![vec!["repo".into()]],
            repository_status: GitHubResourceCheckStatus::NotChecked,
            reference_status: GitHubResourceCheckStatus::NotChecked,
            checked_at,
        })
    }
}

#[test]
fn legacy_agent_access_service_selection_keeps_invalid_error() {
    use layer2_core::sandbox::agent_access::{validate_access_services, AgentAccessError};

    assert_eq!(validate_access_services(&["Valid_Name-9".into()]), Ok(()));
    assert_eq!(
        validate_access_services(&["invalid/name".into()]),
        Err(AgentAccessError::Invalid)
    );
}

#[test]
fn repository_credential_requirement_keeps_legacy_type_and_tags() {
    for (operation, tag) in [
        (
            GitHubRepositoryNeed::PublicRepositoryWrite,
            "public_repository_write",
        ),
        (
            GitHubRepositoryNeed::PrivateRepositoryRead,
            "private_repository_read",
        ),
    ] {
        let legacy_operation: layer2_core::sandbox::RepositoryCredentialRequirement = operation;
        assert_eq!(serde_json::to_value(legacy_operation).unwrap(), json!(tag));
        assert_eq!(
            serde_json::from_value::<GitHubRepositoryNeed>(json!(tag)).unwrap(),
            operation
        );
    }
    assert!(serde_json::from_value::<GitHubRepositoryNeed>(json!("unknown")).is_err());
}

#[tokio::test]
async fn repository_report_keeps_exact_operations_and_optional_fields() {
    let auth = contract_auth(
        http_projection_fixture::PROJECTION,
        "https://provider.example.test",
    );
    let (subscriptions, _, _) = subscription();
    let browser = BrowserConnections::new(
        Arc::new(RepositoryFixture),
        Arc::new(Broker {
            creates: 0.into(),
            descriptions: 0.into(),
            hosted_url: "https://provider.example.test/connect",
            requirements_override: None,
        }),
        subscriptions,
        Some(Arc::new(RepositoryFixture)),
        true,
        false,
    );
    let router = router::<FixtureCaller, FixtureCaller>(browser, auth);
    for operation in [
        None,
        Some("private_repository_read"),
        Some("public_repository_write"),
    ] {
        let target = json!({"type":"agent","id":"fixture"});
        let body = if let Some(operation) = operation {
            json!({"target":target,"github_operation":operation,"github_connection_id":"chosen"})
        } else {
            json!({"target":target})
        };
        let response = router
            .clone()
            .oneshot(request("/auth/connections/repository-access", body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let mut report: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
        let facts = report["ux_v1"].as_object_mut().unwrap();
        assert!(facts.remove("checked_at").unwrap().is_string());
        if operation.is_some() {
            assert!(facts["assessment"]
                .as_object_mut()
                .unwrap()
                .remove("checked_at")
                .unwrap()
                .is_string());
        }
        let mut expected = json!({
            "owner":"owner",
            "github":{"connections":["chosen"]},
            "ux_v1":{
                "target":target,
                "inventory":{"status":"complete","connections":[{
                    "id":"chosen","label":"Fixture","state":"active",
                    "checked_at":"2026-02-03T04:05:06Z","source":"personal",
                    "reported_scopes":null,"observed_scopes":[]
                }]},
                "binding":{"state":"unknown"},
                "actions":{
                    "can_preview":true,"can_approve_exact_connection":false,
                    "can_replace_retained_task_connection":false,
                    "manage_url":"https://provider.example.test/keys"
                }
            }
        });
        if let Some(operation) = operation {
            expected["github_scope_check"] = json!({"status":"insufficient_scope"});
            expected["ux_v1"]["assessment"] = json!({
                "connection_id":"chosen","operation":operation,"scope_status":"insufficient",
                "missing_capabilities":[operation],"accepted_scope_sets":[["repo"]],
                "repository_status":"not_checked","reference_status":"not_checked"
            });
        }
        assert_eq!(report, expected);
    }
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

#[tokio::test]
async fn owner_link_get_and_form_explain_refusals_and_keep_explicit_json() {
    const START: &str = "/auth/service-authorization/start";
    let link = format!(
        "{START}?target=%7B%22type%22%3A%22agent%22%2C%22id%22%3A%22private-target%22%7D&scope={}",
        "a".repeat(64)
    );
    for (enabled, hidden, path, method, status, guidance, code) in [
        (
            false,
            false,
            START,
            "GET",
            404,
            "Contact your administrator",
            "disabled",
        ),
        (
            true,
            false,
            START,
            "GET",
            400,
            "Ask the Agent for a new link",
            "invalid_request",
        ),
        (
            true,
            false,
            "/auth/service-authorization/start?broken",
            "POST",
            400,
            "This link is incomplete",
            "invalid_request",
        ),
        (
            true,
            true,
            &link,
            "GET",
            404,
            "Sign in with the account the Agent belongs to",
            "connection_target_not_found",
        ),
        (
            true,
            false,
            &link,
            "POST",
            403,
            "Sign in with the account the Agent belongs to",
            "account_changed",
        ),
        (
            true,
            false,
            &link,
            "GET",
            503,
            "Nothing was changed",
            "authorization_unknown",
        ),
    ] {
        let auth = contract_auth(
            http_projection_fixture::PROJECTION,
            "https://provider.example.test",
        )
        .with_service_authorization(enabled, None);
        let owner = SubjectId::new("private-owner");
        let cookie = auth.issue_browser_login(owner.clone()).await.unwrap();
        let (app, targets, _) = fixture(auth, hidden, "https://login.example.test/device");
        for accept in ["text/html", "application/json"] {
            let request = Request::builder()
                .uri(path)
                .method(method)
                .extension(FixtureCaller(ConsentCaller {
                    caller: Caller::new(
                        owner.clone(),
                        Authorization::new([Capability::UseOwnSandboxes]),
                    ),
                    credential_source: CredentialSource::Retained,
                    session_owner: Some(owner.clone()),
                    credential: Some(layer1_public::DelegatedCredential::new(
                        "private-credential".into(),
                    )),
                }))
                .header(header::ACCEPT, accept)
                .header(header::COOKIE, format!("cma_session={cookie}"))
                .header(
                    header::ORIGIN,
                    if status == 403 {
                        "https://foreign.example"
                    } else {
                        "https://cma.example.test"
                    },
                )
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("confirm=private-value"))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{path} {method} {accept}");
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            let content = response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .to_owned();
            let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
            if accept == "application/json" {
                assert!(content.ends_with("json"));
                assert_eq!(
                    serde_json::from_slice::<Value>(&bytes).unwrap()["code"],
                    code
                );
            } else {
                let html = std::str::from_utf8(&bytes).unwrap();
                assert!(content.starts_with("text/html") && html.contains(guidance));
                for forbidden in [
                    "<script",
                    "private-owner",
                    "private-target",
                    "private-credential",
                    "private-value",
                    "api-example",
                    "Ask the owner",
                    "\"code\"",
                ] {
                    assert!(!html.contains(forbidden), "{forbidden}");
                }
            }
        }
        assert_eq!(
            targets.reads.load(Ordering::SeqCst),
            if hidden || status == 503 { 2 } else { 0 }
        );
    }
}
