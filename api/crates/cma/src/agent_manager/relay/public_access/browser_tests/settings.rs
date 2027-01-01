use super::super::fixture::CountedStore;
use super::*;
use layer2_core::agent_ownership::OwnershipStore;
use tokio::sync::Barrier;

async fn settings_relay(
    store: Arc<dyn OwnershipStore>,
    browser: &Browser,
    member: &str,
    address: String,
    preview_identity: bool,
) -> (
    Router,
    Arc<OwnershipCoordinator>,
    Arc<Mutex<Vec<OwnershipToken>>>,
) {
    let resources = fixture(browser.auth.clone(), "agt-public", "owner").await;
    let relay = browser_relay(store, &resources, member, address).await;
    relay.enable_settings_owner_routing();
    if preview_identity {
        relay.enable_file_preview_peer_identity();
    }
    let entries = Arc::new(Mutex::new(Vec::new()));
    let route = Router::new().route(
        "/api/v1/agents/{id}/settings",
        axum::routing::patch({
            let entries = entries.clone();
            move || async move {
                let token = layer2_core::agent_ownership::execution_owner()
                    .expect("settings PATCH must execute at its owner");
                entries.lock().unwrap().push(token.clone());
                token.instance_id
            }
        }),
    );
    let app = relay.authenticated_routes(route, browser.auth.clone());
    let app = if preview_identity {
        Relay::file_preview_identity_route(app)
    } else {
        app
    };
    (
        crate::with_request_context(app),
        relay.coordinator.clone(),
        entries,
    )
}

fn settings_request(browser: &Browser) -> Request {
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
    request
}

async fn patch_settings(router: Router, browser: &Browser) -> (usize, usize) {
    let before = browser.provider_calls();
    let response = router.oneshot(settings_request(browser)).await.unwrap();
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
    let browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let (app, owner, _) = settings_relay(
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
    let store = Arc::new(CountedStore::default());
    let owner_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let ingress_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (app, owner, _) = settings_relay(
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
    let (ingress, _, _) = settings_relay(
        store.clone(),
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
    let reads = store.calls.load(Ordering::SeqCst);
    let ingress_calls = patch_settings(ingress.clone(), &ingress_browser).await;
    // Each replica obtains one membership sample and the current owner.
    assert_eq!(store.calls.load(Ordering::SeqCst) - reads, 4);
    let after = owner_browser.provider_calls();
    assert_eq!(ingress_calls, (1, 1));
    assert_eq!((after.0 - before.0, after.1 - before.1), (1, 1));

    owner_browser.logout().await;
    let refused = ingress
        .oneshot(settings_request(&ingress_browser))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    server.abort();
}

#[tokio::test]
async fn settings_patch_checks_browser_and_peer_proofs_independently() {
    let browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let (router, owner, entries) = settings_relay(
        Arc::new(MemoryOwnershipStore::default()),
        &browser,
        "owner",
        "http://127.0.0.1:1".into(),
        true,
    )
    .await;
    let _authority = owner
        .acquire(&AgentId("agt-public".into()))
        .await
        .unwrap()
        .unwrap();
    let mut unverified_hop = settings_request(&browser);
    unverified_hop
        .headers_mut()
        .insert(PROOF, "invalid".parse().unwrap());
    assert_eq!(
        router
            .clone()
            .oneshot(unverified_hop)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    let mut request = settings_request(&browser);
    request.headers_mut().remove(axum::http::header::COOKIE);
    request
        .headers_mut()
        .insert(HEADER, "synthetic-claim".parse().unwrap());
    assert_eq!(
        router.oneshot(request).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(entries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn settings_patch_resolves_committed_owner_after_claim_refusal() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let id = AgentId("agt-public".into());
    let browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (receiver, owner, entries) = settings_relay(
        store.clone(),
        &browser,
        "owner",
        format!("http://{}", listener.local_addr().unwrap()),
        false,
    )
    .await;
    let old = owner.acquire(&id).await.unwrap().unwrap();
    owner.handoff(&old, async { Ok(()) }).await.unwrap();
    let (ingress, _, local) = settings_relay(
        store.clone(),
        &browser,
        "ingress",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    for n in 0..64 {
        store.set_parent(id.clone(), layer2_core::SandboxId(format!("parent-{n}")));
        if crate::agent_manager::relay::tests::preferred_member(store.as_ref(), &id).await
            == "owner"
        {
            break;
        }
    }
    assert_eq!(
        crate::agent_manager::relay::tests::preferred_member(store.as_ref(), &id).await,
        "owner"
    );
    let publish = Arc::new(AtomicBool::new(false));
    let app = receiver.route(
        "/internal/agent-manager/v1/control/{agent}",
        axum::routing::head({
            let publish = publish.clone();
            let id = id.clone();
            move |headers: HeaderMap| {
                let publish = publish.clone();
                let owner = owner.clone();
                let id = id.clone();
                async move {
                    assert!(headers.contains_key(PROOF));
                    if publish.load(Ordering::SeqCst) {
                        owner.acquire(&id).await.unwrap().unwrap();
                    }
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let refused = ingress
        .clone()
        .oneshot(settings_request(&browser))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(entries.lock().unwrap().is_empty());
    publish.store(true, Ordering::SeqCst);
    let accepted = ingress.oneshot(settings_request(&browser)).await.unwrap();
    server.abort();
    let current = store.owner(&id).await.unwrap().unwrap();
    assert!(current.token.epoch > old.token.epoch);
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(entries.lock().unwrap().as_slice(), &[current.token]);
    assert!(local.lock().unwrap().is_empty());
}

#[tokio::test]
async fn settings_patch_uses_owner_committed_during_history_lookup_once() {
    check_owner_publication(false).await;
}

#[tokio::test]
async fn settings_patch_refuses_stale_local_epoch_after_history_lookup() {
    check_owner_publication(true).await;
}

async fn check_owner_publication(retain_old_authority: bool) {
    let barrier = Arc::new(Barrier::new(2));
    let store = Arc::new(CountedStore {
        history_barrier: Some(barrier.clone()),
        ..Default::default()
    });
    let browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let (app, coordinator, entries) = settings_relay(
        store.clone(),
        &browser,
        "owner",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    let id = AgentId("agt-public".into());
    let old = coordinator.acquire(&id).await.unwrap().unwrap();
    if retain_old_authority {
        // Model a lagging local authority after the durable lease changes.
        store.inner.release(&old.token).await.unwrap();
    } else {
        coordinator.handoff(&old, async { Ok(()) }).await.unwrap();
    }
    assert!(store.inner.owner(&id).await.unwrap().is_none());

    let before = browser.provider_calls();
    let publish = async {
        barrier.wait().await;
        let current = if retain_old_authority {
            store
                .inner
                .acquire(&id, "owner")
                .await
                .unwrap()
                .unwrap()
                .token
        } else {
            coordinator
                .acquire(&id)
                .await
                .unwrap()
                .unwrap()
                .token
                .clone()
        };
        assert!(current.epoch > old.token.epoch);
        barrier.wait().await;
        current
    };
    let (response, current) = tokio::time::timeout(std::time::Duration::from_secs(4), async {
        tokio::join!(app.oneshot(settings_request(&browser)), publish)
    })
    .await
    .expect("settings PATCH must finish across owner publication");
    let status = response.unwrap().status();
    assert_eq!(
        store.inner.owner(&id).await.unwrap().unwrap().token,
        current
    );
    assert_eq!(browser.provider_calls(), (before.0 + 1, before.1 + 1));
    if retain_old_authority {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(entries.lock().unwrap().is_empty());
    } else {
        assert_eq!(status, StatusCode::OK);
        assert_eq!(entries.lock().unwrap().as_slice(), &[current]);
    }
}

#[tokio::test]
async fn forwarded_settings_patch_uses_owner_committed_during_history_lookup_once() {
    let barrier = Arc::new(Barrier::new(2));
    let store = Arc::new(CountedStore {
        history_barrier: Some(barrier.clone()),
        ..Default::default()
    });
    let owner_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let ingress_browser = Browser::new(crate::auth::http_projection::PROJECTION, true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (receiver, owner, entries) = settings_relay(
        store.clone(),
        &owner_browser,
        "owner",
        format!("http://{}", listener.local_addr().unwrap()),
        false,
    )
    .await;
    let id = AgentId("agt-public".into());
    let old = owner.acquire(&id).await.unwrap().unwrap();
    owner.handoff(&old, async { Ok(()) }).await.unwrap();
    let (ingress, _, _) = settings_relay(
        store.clone(),
        &ingress_browser,
        "ingress",
        "http://127.0.0.1:1".into(),
        false,
    )
    .await;
    let server = tokio::spawn(async move { axum::serve(listener, receiver).await.unwrap() });
    let before = owner_browser.provider_calls();
    let publish = async {
        barrier.wait().await;
        let current = owner.acquire(&id).await.unwrap().unwrap();
        assert!(current.token.epoch > old.token.epoch);
        barrier.wait().await;
        current
    };
    let (ingress_calls, current) = tokio::time::timeout(std::time::Duration::from_secs(4), async {
        tokio::join!(patch_settings(ingress, &ingress_browser), publish)
    })
    .await
    .expect("forwarded PATCH must finish across owner publication");
    assert_eq!(
        store.inner.owner(&id).await.unwrap().unwrap().token,
        current.token
    );
    assert_eq!(
        entries.lock().unwrap().as_slice(),
        std::slice::from_ref(&current.token)
    );
    assert_eq!(ingress_calls, (1, 1));
    assert_eq!(owner_browser.provider_calls(), (before.0 + 1, before.1 + 1));
    server.abort();
}

#[path = "settings/drain.rs"]
mod drain;
