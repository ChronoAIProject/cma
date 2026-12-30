use super::*;

#[tokio::test]
async fn catalogue_on_the_owner_verifies_the_browser_once() {
    catalogue_request_counts(false).await;
}

#[tokio::test]
async fn catalogue_through_a_peer_verifies_the_browser_once_per_replica() {
    catalogue_request_counts(true).await;
}

async fn catalogue_router(
    store: Arc<MemoryOwnershipStore>,
    browser: &Browser,
    member: &str,
    address: String,
) -> (Router, Arc<OwnershipCoordinator>) {
    let resources = fixture(browser.auth.clone(), "agt-public", "owner").await;
    let relay = browser_relay(store, &resources, member, address).await;
    let route = Router::new().route(
        "/api/v1/agents/{id}/models",
        axum::routing::get(|| async {
            assert_eq!(
                layer2_core::agent_ownership::execution_owner()
                    .unwrap()
                    .instance_id,
                "owner"
            );
            StatusCode::OK
        }),
    );
    (
        crate::with_request_context(relay.authenticated_routes(route, browser.auth.clone())),
        relay.coordinator.clone(),
    )
}

async fn catalogue_request_counts(forward: bool) {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let entry_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (receiver, owner) = catalogue_router(
        store.clone(),
        &owner_browser,
        "owner",
        format!("http://{}", listener.local_addr().unwrap()),
    )
    .await;
    let _authority = owner
        .acquire(&AgentId("agt-public".into()))
        .await
        .unwrap()
        .unwrap();
    let (entry, _) = catalogue_router(
        store,
        &entry_browser,
        "ingress",
        "http://127.0.0.1:1".into(),
    )
    .await;
    let browser = if forward {
        &entry_browser
    } else {
        &owner_browser
    };
    let make_request = || {
        let mut request = Request::builder()
            .method("GET")
            .uri("/api/v1/agents/agt-public/models")
            .body(Body::empty())
            .unwrap();
        request.headers_mut().extend(browser.headers.clone());
        request
    };
    let app = if forward { entry } else { receiver.clone() };
    let server = tokio::spawn(async move { axum::serve(listener, receiver).await.unwrap() });
    let before_entry = entry_browser.provider_calls();
    let before_owner = owner_browser.provider_calls();
    let response = app.clone().oneshot(make_request()).await.unwrap();
    let after_owner = owner_browser.provider_calls();
    let after_entry = entry_browser.provider_calls();
    let entry_count = (
        after_entry.0 - before_entry.0,
        after_entry.1 - before_entry.1,
    );
    let owner_count = (
        after_owner.0 - before_owner.0,
        after_owner.1 - before_owner.1,
    );
    assert_eq!(response.status(), StatusCode::OK);
    owner_browser.logout().await;
    assert_eq!(
        app.oneshot(make_request()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    server.abort();
    assert_eq!(
        (entry_count, owner_count),
        (if forward { (1, 1) } else { (0, 0) }, (1, 1))
    );
}
