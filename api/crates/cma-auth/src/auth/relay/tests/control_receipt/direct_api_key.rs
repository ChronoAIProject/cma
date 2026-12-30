use super::*;

async fn key_fixture() -> Fixture {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let provider = Arc::new(Provider::default());
    let router = Router::new()
        .route(
            "/introspect",
            post(|State(state): State<Arc<Provider>>| async move {
                state.introspection_calls.fetch_add(1, Ordering::SeqCst);
                Json(
                    json!({"sub":"owner", "active":!state.denied.load(Ordering::SeqCst),
                "token_type":"api_key", "aud":"fixture-service", "scope":"proxy",
                "permissions":["cma:sandbox:use"]}),
                )
            }),
        )
        .with_state(provider.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let store = Arc::new(MemoryAuthStore::default());
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: origin.clone(),
            client_id: "fixture".into(),
            client_secret: "fixture".into(),
            public_url: "http://localhost".into(),
        },
        None,
        store.clone(),
    )
    .with_agent_key_service(Some("fixture-service".into()));
    *auth.metadata.write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{origin}/authorize"),
        token_endpoint: format!("{origin}/token"),
        userinfo_endpoint: None,
        introspection_endpoint: Some(format!("{origin}/introspect")),
    });
    let key = format!("nyx_{}", uuid::Uuid::new_v4().simple());
    let mut headers = HeaderMap::new();
    headers.insert("authorization", format!("Bearer {key}").parse().unwrap());
    let resolved = auth.resolve_request(&headers).await.unwrap().unwrap();
    let context = auth.resource_request_context(&resolved);
    assert!(matches!(
        context.credential_source,
        CredentialSource::Independent { .. }
    ));
    Fixture {
        auth,
        store,
        provider,
        headers,
        context,
        login: SecretDigest::identify("review-fixture", "unused"),
        server,
    }
}

async fn lookup_while_authority_changes(
    fixture: &Fixture,
    pause_at: usize,
    change: impl FnOnce(),
) -> (StatusCode, serde_json::Value) {
    let (app, permission) = receipt_router(fixture, pause_at).await;
    let mut response = std::pin::pin!(app.oneshot(receipt_request(fixture)));
    tokio::select! {
        _ = permission.entered.notified() => {}
        early = &mut response => {
            panic!("lookup finished before the permission read: {}", early.unwrap().status());
        }
    }
    change();
    permission.resume.notify_one();
    let response = response.await.unwrap();
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn direct_key_lookup_accepts_current_key_and_refuses_revoked_key_at_ingress() {
    let fixture = key_fixture().await;
    assert_eq!(
        lookup_while_authority_changes(&fixture, 1, || {}).await,
        (StatusCode::OK, json!({"state":"unknown"}))
    );

    fixture.provider.denied.store(true, Ordering::SeqCst);
    let (app, permission) = receipt_router(&fixture, 0).await;
    let response = app.oneshot(receipt_request(&fixture)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(permission.reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn direct_key_lookup_rejects_revocation_during_initial_permission_read() {
    let fixture = key_fixture().await;
    let (status, body) = lookup_while_authority_changes(&fixture, 0, || {
        fixture.provider.denied.store(true, Ordering::SeqCst);
    })
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "authentication_required");
}

#[tokio::test]
async fn direct_key_lookup_rejects_revocation_during_final_permission_read() {
    let fixture = key_fixture().await;
    let (status, body) = lookup_while_authority_changes(&fixture, 1, || {
        fixture.provider.denied.store(true, Ordering::SeqCst);
    })
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "authentication_required");
}

#[tokio::test]
async fn direct_key_lookup_reports_unavailable_custody_store_at_release() {
    let fixture = key_fixture().await;
    let (status, body) = lookup_while_authority_changes(&fixture, 1, || {
        fixture.store.set_unavailable(true);
    })
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "response_unavailable");
}
