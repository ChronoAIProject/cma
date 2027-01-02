use super::{paused_retained_sandbox, MongoSandboxStore};
use crate::auth::{
    keys::{scope_plan_fixture, KeyIssuer},
    persistence::{
        test_observer::{ObservedAuthStore, ReadGate},
        MemoryAuthStore,
    },
    AuthMode, AuthState,
};
use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_auth::{
    access_gap::BindingOffer, AccessHandle, DurableSubjectTokens, SecretValue, SubjectAuthState,
};
use layer2_core::sandbox::store::SandboxStore;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

// Neither token lists the service. Once the offer is off, the issuer decides.
fn token(generation: u8) -> String {
    let claims = json!({"jti":generation,"allow_all_services":false,"allowed_service_ids":[]});
    format!(
        "e30.{}.signature",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

struct Issuer {
    owner: String,
    observed: Arc<ObservedAuthStore>,
    renewal: Arc<ReadGate>,
    calls: Mutex<Vec<&'static str>>,
}

async fn probe(State(issuer): State<Arc<Issuer>>) -> (StatusCode, Json<Value>) {
    let mut calls = issuer.calls.lock().unwrap();
    if calls.is_empty() {
        calls.push("offered");
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid_request"})),
        )
    } else {
        calls.push("off");
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"exchange_not_allowed"})),
        )
    }
}

fn uses(headers: &HeaderMap, generation: u8) -> bool {
    headers["authorization"].as_bytes() == format!("Bearer {}", token(generation)).as_bytes()
}

async fn services(State(issuer): State<Arc<Issuer>>, headers: HeaderMap) -> Json<Value> {
    let mut calls = issuer.calls.lock().unwrap();
    if uses(&headers, 1) {
        assert_eq!(*calls, ["offered"]);
        calls.push("original catalog");
        // Consent already has the original row. Hold the next read, in renewal,
        // before it can observe the concurrently published generation.
        *issuer.observed.held_read.lock().unwrap() = Some(("subject", issuer.renewal.clone()));
    } else {
        assert!(uses(&headers, 2));
        calls.push("successor catalog");
    }
    Json(
        json!([{"id":"first","slug":"model","is_active":true,"credential_source":{"type":"personal"}}]),
    )
}

async fn plan(
    State(issuer): State<Arc<Issuer>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert!(uses(&headers, 2));
    issuer.calls.lock().unwrap().push("successor scope");
    Json(scope_plan_fixture(&issuer.owner, &body, &["backing-node"]))
}

async fn mint(
    State(issuer): State<Arc<Issuer>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert!(uses(&headers, 2));
    assert_eq!(body["allowed_service_ids"], json!(["first"]));
    issuer.calls.lock().unwrap().push("successor key");
    Json(json!({
        "id":"revived-key","full_key":"fixture-material","scopes":"proxy read","state_version":1,
        "allowed_service_ids":body["allowed_service_ids"],"allowed_node_ids":body["allowed_node_ids"],
        "allow_all_services":false,"allow_all_nodes":false
    }))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_retries_with_the_successor_and_mints_once_when_the_offer_turns_off() {
    let (client, db, store) = database().await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    let mut paused = paused_retained_sandbox("sbx_revive_consent");
    paused.credential.reaches = vec![layer2_core::ServiceId::new("model")];
    paused.profile.content.service_scopes = paused.credential.reaches.clone();
    paused.profile.digest = layer2_core::profiles::content_digest(&paused.profile.content).unwrap();
    paused.credential.current.as_mut().unwrap().expires_at = layer2_core::now_rfc3339();
    store.insert_retained_paused_fixture(&paused).await;

    let memory = Arc::new(MemoryAuthStore::default());
    let mut row = SubjectAuthState::new(
        paused.owner.clone(),
        layer2_core::Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(token(1)),
            refresh_token: None,
            expires_at: SystemTime::now() + Duration::from_secs(3600),
        }),
    );
    row.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("binding".into()),
        signing_key: SecretValue::new("fixture".into()),
    });
    memory.put_subject(row.clone()).await.unwrap();
    let issuer = Arc::new(Issuer {
        owner: paused.owner.as_str().to_owned(),
        observed: Arc::new(ObservedAuthStore::new(memory.clone(), Duration::ZERO)),
        renewal: Arc::new(ReadGate::default()),
        calls: Mutex::default(),
    });
    let app = Router::new()
        .route("/oauth/bindings", post(probe))
        .route("/api/v1/user-services", get(services))
        .route("/api/v1/api-keys/scope-plan", post(plan))
        .route("/api/v1/api-keys", post(mint))
        .with_state(issuer.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: base.clone(),
            client_id: "client".into(),
            client_secret: "fixture".into(),
            public_url: "https://client.example.test".into(),
        },
        None,
        issuer.observed.clone(),
    );
    let credentials = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), &base, "test")),
        auth.clone(),
        custody.clone(),
    );
    assert_eq!(auth.probe_key_access().await, BindingOffer::Offered);
    let op = store
        .admit_named_revive_fixture(&paused, "fixture-member", 1, "revive-consent")
        .await;
    let sandbox = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    let generation = sandbox.credential.next_generation().unwrap();
    let issue = || {
        Box::pin(credentials.issue_for_revive(
            &store,
            &custody,
            &sandbox,
            &op,
            generation,
            SystemTime::now(),
        ))
    };
    let replace = async {
        tokio::time::timeout(Duration::from_secs(5), issuer.renewal.reached.notified())
            .await
            .unwrap();
        assert!(auth.key_access_offered());
        assert_eq!(
            *issuer.calls.lock().unwrap(),
            ["offered", "original catalog"]
        );
        assert!(custody.issuance(&sandbox).await.unwrap().is_none());
        row.revision += 1;
        row.token_generation += 1;
        row.tokens.as_mut().unwrap().access_token = SecretValue::new(token(2));
        memory.put_subject(row).await.unwrap();
        assert_eq!(auth.probe_key_access().await, BindingOffer::Off);
        assert!(auth.key_access_off());
        issuer.renewal.release.notify_one();
    };
    let (material, ()) = tokio::join!(issue(), replace);
    let authority = material.unwrap().authority;
    assert_eq!(authority.provider_key_id, "revived-key");
    // Replaying this admission must reuse the accepted key without another request.
    assert_eq!(issue().await.unwrap().authority, authority);
    assert_eq!(
        *issuer.calls.lock().unwrap(),
        [
            "offered",
            "original catalog",
            "off",
            "successor catalog",
            "successor scope",
            "successor key"
        ]
    );
    server.abort();
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleared_connection_uses_only_revised_services_for_consent_and_mint() {
    use crate::trigger::GITHUB_SERVICE;
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialSource,
        SandboxServiceGrant, SandboxServiceScopeRevision, ServiceConnectionSelection,
    };
    use layer2_core::ServiceId;

    let (client, db, store) = database().await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    let mut paused = paused_retained_sandbox("sbx_cleared_connection");
    let git = ServiceId::new(GITHUB_SERVICE);
    let revised = vec![git.clone()];
    paused.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: git.clone(),
                connection_id: "old".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "fixture/private".into(),
        },
    };
    paused.credential.reaches = vec![git, ServiceId::new("original")];
    paused.profile.content.service_scopes = paused.credential.reaches.clone();
    paused.profile.digest = layer2_core::profiles::content_digest(&paused.profile.content).unwrap();
    paused.credential.service_grants.push(SandboxServiceGrant {
        services: vec![ServiceId::new("removed")],
        authorized_by: paused.owner.clone(),
        authorized_at: paused.updated_at.clone(),
        credential_generation_floor: 1,
    });
    paused.credential.key_generation = 2;
    paused.credential.service_scope = Some(SandboxServiceScopeRevision {
        revision: 2,
        services: revised.clone(),
        connection: None,
        authorized_by: paused.owner.clone(),
        authorized_at: paused.updated_at.clone(),
        credential_generation_floor: 2,
        runtime: paused
            .lifecycle
            .suspended_runtime
            .as_deref()
            .unwrap()
            .clone(),
        runtime_services: paused.credential.reaches.clone(),
    });
    paused.credential.current.as_mut().unwrap().expires_at = layer2_core::now_rfc3339();
    paused.revision = 3;
    paused.validate().unwrap();
    // Restore an already revised row. Creation cannot include grants or revisions.
    store
        .sandboxes
        .insert_one(crate::store::sandboxes::sandbox_document(&paused, 0).unwrap())
        .await
        .unwrap();
    crate::dependency_test_support::owner_epoch_contract::seed_owner_epoch(
        &client, &db, &paused, 1,
    )
    .await;

    let memory = Arc::new(MemoryAuthStore::default());
    let claims = json!({"allow_all_services":false,"allowed_service_ids":["current"]});
    let token = format!(
        "e30.{}.signature",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let mut row = SubjectAuthState::new(
        paused.owner.clone(),
        layer2_core::Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(token),
            refresh_token: None,
            expires_at: SystemTime::now() + Duration::from_secs(3600),
        }),
    );
    row.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("binding".into()),
        signing_key: SecretValue::new("fixture".into()),
    });
    memory.put_subject(row).await.unwrap();

    type Calls = Arc<Mutex<Vec<&'static str>>>;
    let calls = Calls::default();
    let owner = paused.owner.as_str().to_owned();
    let app = Router::new()
        .route("/oauth/bindings", post(|| async {
            (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid_request"})))
        }))
        .route("/api/v1/user-services", get(|State(calls): State<Calls>| async move {
            calls.lock().unwrap().push("listing");
            Json(json!([{"id":"current","slug":GITHUB_SERVICE,"is_active":true,
                "credential_source":{"type":"personal"}}]))
        }))
        .route("/api/v1/api-keys/scope-plan", post(move |State(calls): State<Calls>, Json(body): Json<Value>| async move {
            assert_eq!(body["selected_service_ids"], json!(["current"]));
            calls.lock().unwrap().push("scope");
            Json(scope_plan_fixture(&owner, &body, &["backing-node"]))
        }))
        .route("/api/v1/api-keys", post(|State(calls): State<Calls>, Json(body): Json<Value>| async move {
            assert_eq!(body["allowed_service_ids"], json!(["current"]));
            calls.lock().unwrap().push("mint");
            Json(json!({
                "id":"revised-key","full_key":"fixture-material","scopes":"proxy read","state_version":1,
                "allowed_service_ids":body["allowed_service_ids"],"allowed_node_ids":body["allowed_node_ids"],
                "allow_all_services":false,"allow_all_nodes":false
            }))
        }))
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: base.clone(),
            client_id: "client".into(),
            client_secret: "fixture".into(),
            public_url: "https://client.example.test".into(),
        },
        None,
        memory,
    );
    assert_eq!(auth.probe_key_access().await, BindingOffer::Offered);
    let credentials = ManagedSandboxCredentials::new(
        Arc::new(KeyIssuer::new(reqwest::Client::new(), &base, "test")),
        auth,
        custody.clone(),
    );
    let op = store
        .admit_named_revive_fixture(&paused, "fixture-member", 1, "revive-cleared")
        .await;
    let sandbox = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    let generation = sandbox.credential.next_generation().unwrap();
    let issue = || {
        Box::pin(credentials.issue_for_revive(
            &store,
            &custody,
            &sandbox,
            &op,
            generation,
            SystemTime::now(),
        ))
    };
    let material = issue().await.unwrap();
    assert!(material.github_route.is_none());
    assert_eq!(
        material.authority.grant_fingerprint,
        layer2_core::profiles::content_digest(&revised).unwrap()
    );
    assert_eq!(issue().await.unwrap().authority, material.authority);
    // One listing for consent, one for preparation. No exact broker or repository is needed.
    assert_eq!(
        *calls.lock().unwrap(),
        ["listing", "listing", "scope", "mint"]
    );
    server.abort();
    client.database(&db).drop().await.unwrap();
}
