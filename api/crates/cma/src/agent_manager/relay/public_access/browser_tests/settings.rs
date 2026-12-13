use super::*;

async fn settings_relay(
    store: Arc<MemoryOwnershipStore>,
    browser: &Browser,
    member: &str,
    address: String,
    preview_identity: bool,
) -> (Router, Arc<OwnershipCoordinator>) {
    let resources = fixture(browser.auth.clone(), "agt-public", "owner").await;
    let relay = browser_relay(store, &resources, member, address).await;
    relay.enable_settings_owner_routing();
    if preview_identity {
        relay.enable_file_preview_peer_identity();
    }
    let route = Router::new().route(
        "/api/v1/agents/{id}/settings",
        axum::routing::patch(|| async {
            layer2_core::agent_ownership::execution_owner()
                .expect("settings PATCH must execute at its owner")
                .instance_id
        }),
    );
    let app = relay.authenticated_routes(route, browser.auth.clone());
    let app = if preview_identity {
        Relay::file_preview_identity_route(app)
    } else {
        app
    };
    (crate::with_request_context(app), relay.coordinator.clone())
}

async fn patch_settings(router: Router, browser: &Browser) -> (usize, usize) {
    let mut request = Request::builder()
        .method(Method::PATCH)
        .uri("/api/v1/agents/agt-public/settings")
        .header("idempotency-key", "browser-settings")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"model":"model-b","reasoning_effort":"high","permission_mode":"guarded"}"#,
        ))
        .unwrap();
    request.headers_mut().extend(browser.headers.clone());
    let before = browser.provider_calls();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 64)
            .await
            .unwrap(),
        "owner"
    );
    let after = browser.provider_calls();
    (after.0 - before.0, after.1 - before.1)
}

#[tokio::test]
async fn same_owner_settings_patch_verifies_browser_once_without_file_preview() {
    let browser = Browser::new(true).await;
    let (app, owner) = settings_relay(
        Arc::new(MemoryOwnershipStore::default()),
        &browser,
        "owner",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    let _authority = owner
        .acquire(&AgentId("agt-public".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(patch_settings(app, &browser).await, (1, 1));
}

#[tokio::test]
async fn forwarded_settings_patch_revalidates_browser_at_the_owner() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner_browser = Browser::new(true).await;
    let ingress_browser = Browser::new(true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (app, owner) = settings_relay(
        store.clone(),
        &owner_browser,
        "owner",
        format!("http://{}", listener.local_addr().unwrap()),
        true,
    )
    .await;
    let _authority = owner
        .acquire(&AgentId("agt-public".into()))
        .await
        .unwrap()
        .unwrap();
    let (ingress, _) = settings_relay(
        store,
        &ingress_browser,
        "ingress",
        "http://127.0.0.1:1".into(),
        true,
    )
    .await;
    let app = app.layer(axum::middleware::from_fn(
        |req: Request, next: Next| async move {
            assert!(req.headers().contains_key(PROOF), "expected a signed hop");
            assert!(
                !req.headers().contains_key(HEADER),
                "settings identity must stay local"
            );
            next.run(req).await
        },
    ));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let before = owner_browser.provider_calls();
    let ingress_calls = patch_settings(ingress, &ingress_browser).await;
    let after = owner_browser.provider_calls();
    server.abort();
    assert!(
        after.0 > before.0,
        "owner must perform its own userinfo check"
    );
    assert!(
        after.1 > before.1,
        "owner must perform its own introspection"
    );
    assert_eq!(ingress_calls, (1, 1));
}
