use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_key_approves_another_sandbox_with_only_the_introspected_parent_id() {
    let f = fixture(true).await;
    // No identity verifier, cookie, signed header or optional principal claims.
    let auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: f.base.clone(),
            client_id: "receiver".into(),
            client_secret: Default::default(),
            public_url: "https://cma.example/agent-manager".into(),
        },
        None,
        f.store.clone(),
    )
    .with_agent_key_service(Some("cma-service".into()));
    *auth.fixture_metadata().write().await = Some(f.metadata.clone());
    let service = AgentAccessService::new(
        f.requests.clone(),
        auth.clone(),
        Arc::new(SandboxPolicy {
            baseline_services: vec![],
            ..Default::default()
        }),
    )
    .with_proxy_approvals(auth.clone());
    let app = layer1_public::rest::agent_access_requests_router(service).layer(
        axum::middleware::from_fn_with_state(auth.clone(), attach_subject),
    );
    let send = |kind: &str| {
        let request = Request::post(f.path.as_str())
            .header("authorization", format!("Bearer {}{kind}", "nyx_"))
            .header("content-type", "application/json")
            .header("idempotency-key", "direct-approval")
            .body(Body::from(json!({"services":["calendar"]}).to_string()))
            .unwrap();
        app.clone().oneshot(request)
    };
    let read = || f.requests.agent_access_request(&f.pending.id);
    assert_eq!(
        send("foreign").await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    f.detail.lock().unwrap()["allowed_service_ids"] = json!(["cma-route"]);
    assert_eq!(
        send("direct").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    f.detail.lock().unwrap()["allowed_service_ids"] = json!(["cma-route", "calendar-route"]);
    let revocations = f
        .client
        .database(&f.name)
        .collection::<mongodb::bson::Document>("sandbox_credential_revocations");
    let target = f.pending.requester.sandbox_id.as_str();
    let own = revocations
        .insert_one(
            mongodb::bson::doc! {"sandbox_id":target,"owner":"owner","provider_key_id":"outside"},
        )
        .await
        .unwrap()
        .inserted_id;
    assert_eq!(
        send("direct").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    revocations
        .delete_one(mongodb::bson::doc! {"_id":own})
        .await
        .unwrap();
    revocations.insert_one(mongodb::bson::doc!{"sandbox_id":"different","owner":"owner","provider_key_id":"outside"}).await.unwrap();
    assert_eq!(read().await.unwrap().unwrap(), f.pending);
    assert_eq!(send("direct").await.unwrap().status(), StatusCode::OK);
    let approved = read().await.unwrap().unwrap();
    assert_eq!(approved.phase, AgentAccessPhase::Connecting);
    assert_eq!(send("direct").await.unwrap().status(), StatusCode::OK);
    assert_eq!(read().await.unwrap().unwrap(), approved);
    let Some(AgentAccessDecision::Approved { authorization, .. }) = &approved.decision else {
        panic!("expected approval")
    };
    assert!(authorization.authority_id.starts_with("personal:"));
    assert_eq!(send("second").await.unwrap().status(), StatusCode::OK);
    // A caller that now belongs to this Sandbox cannot even replay.
    revocations
        .insert_one(
            mongodb::bson::doc! {"sandbox_id":target,"owner":"owner","provider_key_id":"second"},
        )
        .await
        .unwrap();
    assert_eq!(
        send("second").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    f.active.store(false, Ordering::SeqCst);
    assert_eq!(
        send("direct").await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(read().await.unwrap().unwrap(), approved);
    f.close().await;
}
