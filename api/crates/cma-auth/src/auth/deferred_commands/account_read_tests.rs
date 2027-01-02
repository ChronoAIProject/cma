use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    middleware,
    routing::post,
    Router,
};
use layer1_public::rest::{
    self,
    account_quota::*,
    creation_outcomes::{self as creation, LOOKUP_PATH},
};
use layer2_core::{
    account_deletion::{
        AccountDeletionError, AccountDeletionService, AccountStanding, MemoryAccountDeletionStore,
        OwnerSessionAuthority,
    },
    legal_consent::{LegalConsentService, LegalTerms, MemoryLegalConsentStore},
    sandbox::{
        privacy_export::PrivacyExport,
        store::{AgentLogStore, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentReadService, AgentTranscript, AgentTranscriptPage,
        AgentTranscriptPageRequest,
    },
    AgentId, Caller, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::{responses_receipt_fixture::*, test_fixture::Reply};
use crate::auth;

const QUOTA: &str = "/api/v1/account/quota";
const TERMS: &str = "/api/v1/account/legal-consent";
const DELETION: &str = "/api/v1/account/deletion";
const INVENTORY: &str = "/api/v1/account/privacy-export";
const TRANSCRIPT: &str = "/api/v1/account/privacy-export/agents/agt_fixture/transcript";
const SESSION: &str = "/auth/session";
const READS: [&str; 6] = [QUOTA, TERMS, DELETION, INVENTORY, TRANSCRIPT, LOOKUP_PATH];

#[derive(Default)]
struct Source(AtomicBool);

#[async_trait::async_trait]
impl AccountStanding for Source {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

#[async_trait::async_trait]
impl AccountQuotaReader for Source {
    async fn read(&self, caller: &Caller) -> AccountQuota {
        AccountQuota {
            sandbox_creation_services: vec!["service-a".into(), "service-b".into()],
            sandboxes: None,
            daily_model_budget: DailyModelBudget::Inactive,
            request_rates: RequestRates {
                default_per_minute: if caller.subject.as_str() == "owner" {
                    10
                } else {
                    20
                },
                create_per_minute: 2,
                input_per_minute: 1,
                response_input_tier: false,
            },
        }
    }
}

#[async_trait::async_trait]
impl AgentLogStore for Source {
    async fn append_agent_log(
        &self,
        _: &AgentId,
        _: String,
        _: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        panic!("read attempted to write")
    }
    async fn agent_log(
        &self,
        _: &AgentId,
        _: u64,
        _: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        panic!("export attempted a legacy read")
    }
    async fn agent_log_export_page(
        &self,
        agent: &Agent,
        _: &AgentTranscriptPageRequest,
    ) -> Result<Option<AgentTranscriptPage>, SandboxStoreError> {
        Ok(Some(AgentTranscriptPage {
            transcript: AgentTranscript {
                agent_id: agent.id.clone(),
                through_seq: agent.conversation.last_seq,
                turns: vec![],
            },
            next: None,
        }))
    }
}

#[async_trait::async_trait]
impl creation::Backend for Source {
    fn deployment(&self) -> &str {
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    }
    fn terminal_settlement_enabled(&self) -> bool {
        false
    }
    fn validation_settlement_enabled(&self) -> bool {
        false
    }

    async fn lookup(
        &self,
        identity: &creation::Identity<'_>,
        _: &creation::LookupRequest,
    ) -> Result<creation::Outcome, StatusCode> {
        assert_eq!(identity.owner.as_str(), "owner");
        assert_eq!(identity.key, "same-operation");
        Ok(creation::Outcome::created(
            &identity.digest(),
            "1",
            "sandbox".into(),
            None,
        ))
    }
    async fn begin(&self, _: &creation::Identity<'_>) -> Result<creation::Begin, StatusCode> {
        panic!("lookup attempted to create a Sandbox")
    }
    async fn refuse_validation(
        &self,
        _: &creation::Identity<'_>,
        _: creation::ValidationRefusal,
    ) -> Result<(), StatusCode> {
        panic!("lookup attempted to write a refusal")
    }
    async fn refuse_direct(
        &self,
        _: &SubjectId,
        _: &layer2_core::sandbox::store::CreationFence,
        _: creation::RefusalCode,
    ) -> Result<bool, StatusCode> {
        panic!("lookup attempted to write a refusal")
    }
}

fn routes(h: &ResponsesHarness, source: Arc<Source>) -> Router {
    let auth = h.auth_fixture.auth.clone();
    let reads = AgentReadService::new(h.sandbox_store.clone(), Arc::new(NoRuntimeResources))
        .with_resource_access(h.access.clone());
    let terms = LegalTerms::new(
        "1",
        "https://example.test/terms",
        "https://example.test/privacy",
    )
    .unwrap();
    Router::new()
        .merge(rest::account_quota::router(source.clone()))
        .merge(creation::router(source.clone()))
        .merge(rest::legal_consent::legal_consent_router(Arc::new(
            LegalConsentService::new(Some(terms), Arc::new(MemoryLegalConsentStore::default())),
        )))
        .merge(rest::account_deletion_router(Arc::new(
            AccountDeletionService::new(
                Arc::new(MemoryAccountDeletionStore::default()),
                source.clone(),
                true,
            ),
        )))
        .merge(rest::privacy_export::router(Arc::new(PrivacyExport::new(
            reads,
            source.clone(),
            source,
        ))))
        .merge(auth::router(auth.clone()))
        .layer(middleware::from_fn(
            |request: Request<Body>, next: middleware::Next| async move {
                if request.headers().contains_key("x-expect-key") {
                    assert!(request
                        .extensions()
                        .get::<OwnerSessionAuthority>()
                        .is_none());
                }
                next.run(request).await
            },
        ))
        .layer(middleware::from_fn_with_state(auth, auth::attach_subject))
}

fn evidence(id: &str) -> Value {
    json!({"active":true,"sub":"owner","aud":"fixture-agent-key-service","scope":"proxy",
        "token_type":"api_key","jti":id,"permissions":["cma:sandbox:use"]})
}

async fn set_key(h: &ResponsesHarness, claims: Value) -> String {
    *h.auth_fixture.provider.agent_introspection.write().await = Some(Reply::json(claims));
    format!("nyxid_ag_{}", uuid::Uuid::new_v4())
}

fn as_bearer(request: &mut Request<Body>, bearer: &str) {
    request.headers_mut().remove(header::COOKIE);
    request.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {bearer}").parse().unwrap(),
    );
    if auth::agent_keys::is_agent_key(bearer) {
        request
            .headers_mut()
            .insert("x-expect-key", "1".parse().unwrap());
    }
}

async fn call(
    app: &Router,
    h: &ResponsesHarness,
    token: Option<&str>,
    path: &str,
    write: bool,
) -> (StatusCode, Value) {
    let (method, body) = match (path, write) {
        (TERMS, true) => (Method::PUT, Some(json!({"version":"1"}))),
        (DELETION, true) => (Method::POST, Some(json!({"acknowledge":"irreversible"}))),
        (LOOKUP_PATH, _) => (
            Method::POST,
            Some(json!({
                "version":1,"deployment":"a".repeat(64),"method":"POST","path":"/api/v1/sandboxes",
                "idempotency_key":"same-operation",
                "fingerprint":{"algorithm":"sha256-wire-v1","digest":"b".repeat(64)}
            })),
        ),
        _ => (Method::GET, None),
    };
    let mut request = h.request(method, path, Some("same-operation"), body);
    if let Some(token) = token {
        as_bearer(&mut request, token);
    }
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65_536)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[test]
fn direct_account_reads_preserve_writes_and_erasure_boundaries() {
    run_on_large_stack(|| async {
        let standing = Arc::new(Source::default());
        let (h, _) = ResponsesHarness::account_reads(standing.clone()).await;
        let app = routes(&h, standing.clone());
        let owner = uuid::Uuid::new_v4().to_string();
        for caller in [None, Some(owner.as_str())] {
            for (path, expected) in [(TERMS, 200), (DELETION, 202)] {
                assert_eq!(
                    call(&app, &h, caller, path, true).await.0,
                    expected,
                    "{path}"
                );
            }
            for path in READS {
                let expected = if path == LOOKUP_PATH && caller.is_some() {
                    403
                } else {
                    200
                };
                assert_eq!(
                    call(&app, &h, caller, path, false).await.0,
                    expected,
                    "{path}"
                );
            }
        }
        for id in ["external", "sandbox"] {
            let key = set_key(&h, evidence(id)).await;
            for path in READS {
                let (status, result) = call(&app, &h, Some(&key), path, false).await;
                assert_eq!(status, 200, "{path} {id}");
                match path {
                    QUOTA => assert_eq!(result["request_rates"]["default_per_minute"], 10),
                    TERMS => assert!(result["accepted_at"].is_string()),
                    DELETION => assert_eq!(result["status"], "running"),
                    INVENTORY => assert_eq!(result["agents"][0]["id"], "agt_fixture"),
                    TRANSCRIPT => assert_eq!(result["manifest"]["agent_id"], "agt_fixture"),
                    _ => assert_eq!(result["result"]["sandbox_id"], "sandbox"),
                }
                assert_eq!(
                    call(&app, &h, Some(&key), path, false).await.1,
                    result,
                    "{path}"
                );
            }
            for path in [TERMS, DELETION] {
                assert_eq!(
                    call(&app, &h, Some(&key), path, true).await.0,
                    403,
                    "{path}"
                );
            }
            let (_, session) = call(&app, &h, Some(&key), SESSION, false).await;
            assert_eq!(session["privacy_export"], true);
            assert_eq!(
                session["model_credits_management_url"],
                "https://identity.example.test/billing"
            );
            assert!(!session["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!("delete_own_account")));
        }
        standing.0.store(true, Ordering::SeqCst);
        let key = set_key(&h, evidence("during-erasure")).await;
        for path in READS {
            let status = call(&app, &h, Some(&key), path, false).await.0;
            assert_eq!(status, if path == DELETION { 200 } else { 403 }, "{path}");
        }
        assert_eq!(call(&app, &h, Some(&key), DELETION, true).await.0, 403);
        let (_, session) = call(&app, &h, Some(&key), SESSION, false).await;
        assert!(session["privacy_export"].is_null());
        assert!(session["model_credits_management_url"].is_null());
    });
}

#[test]
fn direct_account_reads_require_personal_live_service_evidence() {
    run_on_large_stack(|| async {
        let standing = Arc::new(Source::default());
        let (h, _) = ResponsesHarness::account_reads(standing.clone()).await;
        let app = routes(&h, standing);
        for (field, value) in [
            ("aud", json!("other")),
            ("exp", json!(1)),
            ("active", json!(false)),
            ("jti", Value::Null),
            ("org_id", json!("org")),
            ("owner_sub", json!("other")),
        ] {
            let mut claims = evidence("external");
            claims[field] = value;
            let key = set_key(&h, claims).await;
            for path in READS {
                let status = call(&app, &h, Some(&key), path, false).await.0;
                assert!(
                    matches!(status.as_u16(), 401 | 403),
                    "{field} {path} {status}"
                );
            }
        }
        let mut claims = evidence("limited");
        claims["permissions"] = json!([]);
        let key = set_key(&h, claims).await;
        let (_, session) = call(&app, &h, Some(&key), SESSION, false).await;
        assert!(session["model_credits_management_url"].is_null());
        for path in [INVENTORY, TRANSCRIPT, LOOKUP_PATH] {
            assert_eq!(
                call(&app, &h, Some(&key), path, false).await.0,
                403,
                "{path}"
            );
        }
        let mut claims = evidence("foreign");
        claims["sub"] = json!("foreign");
        let key = set_key(&h, claims).await;
        for (path, expected) in [(TRANSCRIPT, 404), (DELETION, 404), (LOOKUP_PATH, 403)] {
            assert_eq!(
                call(&app, &h, Some(&key), path, false).await.0,
                expected,
                "{path}"
            );
        }
        assert_eq!(
            call(&app, &h, Some(&key), QUOTA, false).await.1["request_rates"]["default_per_minute"],
            20
        );
        assert_eq!(
            call(&app, &h, Some(&key), INVENTORY, false).await.1["agents"],
            json!([])
        );
    });
}

#[test]
fn direct_creation_lookup_requires_live_owner_permission_without_refresh() {
    run_on_large_stack(|| async {
        let standing = Arc::new(Source::default());
        let (h, mut owner) = ResponsesHarness::account_reads(standing.clone()).await;
        let app = routes(&h, standing);
        let key = set_key(&h, evidence("external")).await;
        *h.auth_fixture.provider.introspection.write().await =
            Reply::json(json!({"active":true,"sub":"owner","permissions":[]}));
        assert_eq!(call(&app, &h, Some(&key), LOOKUP_PATH, false).await.0, 403);
        owner.tokens.as_mut().unwrap().expires_at = std::time::UNIX_EPOCH;
        h.auth_fixture.store.put_subject(owner).await.unwrap();
        assert_eq!(call(&app, &h, Some(&key), LOOKUP_PATH, false).await.0, 503);
        assert_eq!(
            h.auth_fixture
                .provider
                .exchange_requests
                .load(Ordering::SeqCst),
            0
        );
        h.auth_fixture
            .store
            .remove_subject(&SubjectId::new("owner"))
            .await;
        assert_eq!(call(&app, &h, Some(&key), LOOKUP_PATH, false).await.0, 403);
    });
}

#[test]
fn direct_creation_lookup_rechecks_the_same_key_after_lookup() {
    run_on_large_stack(|| async {
        let (h, _) = ResponsesHarness::account_reads(Arc::new(Source::default())).await;
        for status in [StatusCode::OK, StatusCode::CONFLICT] {
            let key = set_key(&h, evidence("initial")).await;
            let provider = h.auth_fixture.provider.clone();
            let app = Router::new()
                .route(
                    LOOKUP_PATH,
                    post(move || async move {
                        *provider.agent_introspection.write().await =
                            Some(Reply::json(evidence("changed")));
                        status
                    }),
                )
                .layer(middleware::from_fn_with_state(
                    h.auth_fixture.auth.clone(),
                    auth::attach_subject,
                ));
            assert_eq!(call(&app, &h, Some(&key), LOOKUP_PATH, false).await.0, 403);
        }
    });
}

#[test]
fn direct_account_reads_keep_input_and_cancel_receipts_in_their_original_namespace() {
    run_on_large_stack(|| async {
        let (h, _) = ResponsesHarness::account_reads(Arc::new(Source::default())).await;
        let key = set_key(&h, evidence("original")).await;
        let post = |path: &str, token: &str, body| {
            let id = if path.contains("/controls") {
                "cancel-operation"
            } else {
                "operation"
            };
            let mut request = h.request(Method::POST, path, Some(id), Some(body));
            as_bearer(&mut request, token);
            h.send(request)
        };
        let input = json!({"input":"message","stream":true});
        let base = "/api/v2/agents/agt_fixture/responses";
        let submit = post(base, &key, input.clone()).await;
        assert_eq!(submit.status(), 200);
        let response = submit.headers()["x-cma-response-id"].to_str().unwrap();
        let receipt = format!("{base}/receipt");
        h.execute_next().await;
        let controls = format!("{base}/{response}/controls");
        let mut read = h.request(Method::GET, &controls, None, None);
        as_bearer(&mut read, &key);
        let (status, state) = read_json(h.send(read).await).await;
        assert_eq!(status, 200);
        let cancel = json!({"turn_sequence":state["target"]["turn_sequence"],
            "expected_agent_revision":state["agent_revision"],"command":{"type":"cancel"}});
        let lookup = format!("{controls}/lookup");
        let unknown = (StatusCode::OK, json!({"state":"unknown"}));
        assert_eq!(
            read_json(post(&lookup, &key, cancel.clone()).await).await,
            unknown
        );
        let (status, admitted) = read_json(post(&controls, &key, cancel.clone()).await).await;
        assert_eq!(status, 202);
        for _ in 0..2 {
            let (status, row) = read_json(post(&receipt, &key, input.clone()).await).await;
            assert_eq!(status, 200);
            assert_eq!(row["receipt"]["response_id"], response);
            let (status, row) = read_json(post(&lookup, &key, cancel.clone()).await).await;
            assert_eq!(status, 200);
            assert_eq!(row, json!({"state":"admitted","control":admitted}));
        }
        let wrong = format!("{base}/resp_other/controls/lookup");
        let (status, conflict) = read_json(post(&wrong, &key, cancel.clone()).await).await;
        assert_eq!(status, 409);
        assert_eq!(conflict["error"]["code"], "agent_command_key_conflict");
        let other = set_key(&h, evidence("replacement")).await;
        assert_eq!(
            read_json(post(&receipt, &other, input).await).await,
            (StatusCode::OK, Value::Null)
        );
        assert_eq!(
            read_json(post(&lookup, &other, cancel).await).await,
            (StatusCode::OK, json!({"state":"unknown"}))
        );
    });
}
