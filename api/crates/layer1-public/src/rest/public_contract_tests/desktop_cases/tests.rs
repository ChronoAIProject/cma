use super::*;
use axum::body::to_bytes;
use layer2_core::sandbox::{store::SandboxSessionStore, DesktopError, DesktopFrame};
use std::sync::atomic::Ordering;
use tower::ServiceExt;

fn websocket() -> Request<Body> {
    Request::builder()
        .uri("/api/v1/agents/agt_contract/desktop/ws")
        .header("connection", "upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "YWFhYWFhYWFhYWFhYWFhYQ==")
        .header("origin", "https://cma.example")
        .body(Body::empty())
        .unwrap()
}

async fn unavailable(response: Response) {
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()["retry-after"], "1");
    assert_eq!(response.headers()["cache-control"], "no-store, private");
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    assert!(!response.headers().contains_key("set-cookie"));
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/desktop_authority_unavailable",
            "title": "desktop_authority_unavailable", "status": 503,
            "detail": "desktop session authority is temporarily unavailable",
            "code": "desktop_authority_unavailable"
        })
    );
}

fn no_effects(ownership: &ownership::Ownership) {
    let state = ownership.state.lock().unwrap();
    assert!(state.claim.is_none() && state.receiver.is_none());
    assert_eq!(
        (state.writes, state.opens, state.frames, state.releases),
        (0, 0, 0, 0)
    );
}

#[tokio::test]
async fn absent_and_disabled_public_desktop_refuse_discovery_and_upgrade_without_effects() {
    for mode in ["desktop_default", "desktop_disabled"] {
        let f = fixture(mode).await;
        let request = Request::builder()
            .uri("/api/v1/agents/agt_contract/desktop")
            .extension(AuthenticatedSubject(SubjectId::new("owner-a")))
            .extension(f.scenario.authorization.clone())
            .body(Body::empty())
            .unwrap();
        unavailable(f.scenario.router.clone().oneshot(request).await.unwrap()).await;
        unavailable(upgrade_response(&f.scenario, websocket()).await).await;
        no_effects(&f.ownership);
        assert_eq!(f.ownership.checks.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn protected_public_desktop_requires_present_and_current_credential_authority() {
    for mode in ["desktop_no_authority", "desktop_owner"] {
        let f = fixture(mode).await;
        f.ownership.revoked.store(true, Ordering::SeqCst);
        unavailable(upgrade_response(&f.scenario, websocket()).await).await;
        no_effects(&f.ownership);
        assert_eq!(
            f.ownership.checks.load(Ordering::SeqCst),
            usize::from(mode == "desktop_owner")
        );
    }
}

#[tokio::test]
async fn protected_public_relay_revalidates_authority_and_releases_after_receiver_revoke() {
    let f = fixture("desktop_owner").await;
    assert_eq!(
        upgrade_response(&f.scenario, websocket()).await.status(),
        101
    );
    assert!(f.ownership.checks.load(Ordering::SeqCst) >= 2);
    let state = f.ownership.state.lock().unwrap();
    assert!(state.claim.is_none() && state.receiver.is_none());
    assert_eq!((state.writes, state.opens, state.releases), (1, 1, 1));
    assert!(state.frames >= 3);
}

#[tokio::test]
async fn protected_relay_forwards_frames_while_independent_storage_renewal_waits() {
    use std::time::Duration;

    let fixture = fixture("desktop_owner").await;
    fixture
        .ownership
        .block_renewal
        .store(true, Ordering::SeqCst);
    let scenario = fixture.scenario;
    let router = scenario
        .router
        .layer(Extension(AuthenticatedSubject(SubjectId::new("owner-a"))))
        .layer(Extension(scenario.authorization));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let _server = AbortServer(server);
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/api/v1/agents/agt_contract/desktop/ws"
    ))
    .await
    .unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::Binary(b"RFB 003.008\n".to_vec())
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        fixture.ownership.renewal_entered.notified(),
    )
    .await
    .expect("renewal must reach its storage wait");
    let input = Message::Binary(vec![1, 2, 3]);
    socket.send(input.clone()).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .expect("frame relay must continue during renewal")
            .unwrap()
            .unwrap(),
        input
    );
    assert_eq!(fixture.ownership.state.lock().unwrap().writes, 1);
    fixture.ownership.resume_renewal.notify_one();
    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn upgraded_desktop_retains_request_custody_through_exact_claim_release() {
    use std::time::Duration;

    use axum::middleware::{from_fn_with_state, Next};
    use tokio::sync::Semaphore;

    let fixture = fixture("desktop_owner").await;
    fixture
        .ownership
        .block_release
        .store(true, Ordering::SeqCst);
    let permits = Arc::new(Semaphore::new(1));
    let scenario = fixture.scenario;
    let router = scenario
        .router
        .layer(Extension(AuthenticatedSubject(SubjectId::new("owner-a"))))
        .layer(Extension(scenario.authorization))
        .layer(from_fn_with_state(
            permits.clone(),
            |axum::extract::State(permits): axum::extract::State<Arc<Semaphore>>,
             request: Request<Body>,
             next: Next| async move {
                let permit = Arc::new(permits.acquire_owned().await.unwrap());
                crate::request_custody::scope(permit, next.run(request)).await
            },
        ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let _server = AbortServer(server);
    let (mut socket, response) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/api/v1/agents/agt_contract/desktop/ws"
    ))
    .await
    .unwrap();
    assert_eq!(response.status(), 101);
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::Binary(b"RFB 003.008\n".to_vec())
    );
    assert!(permits.try_acquire().is_err());

    socket.close(None).await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(2),
        fixture.ownership.release_entered.notified(),
    )
    .await
    .expect("desktop close must reach exact claim release");
    assert!(permits.try_acquire().is_err());
    fixture.ownership.resume_release.notify_one();
    let _permit = tokio::time::timeout(Duration::from_secs(3), permits.acquire())
        .await
        .expect("desktop cleanup must settle before its generation can retire")
        .unwrap();
    let state = fixture.ownership.state.lock().unwrap();
    assert!(state.receiver.is_none() && state.claim.is_none());
    assert_eq!(state.releases, 1);
}

#[tokio::test]
async fn protected_busy_holder_closes_exactly_and_delayed_cleanup_cannot_release_successor() {
    let f = fixture("desktop_busy").await;
    let caller = Caller::new(SubjectId::new("owner-a"), f.scenario.authorization.clone());
    let id = AgentId("agt_contract".into());
    assert!(matches!(
        f.service.available(&caller, &id).await,
        Err(DesktopError::Busy)
    ));
    let old = f.ownership.state.lock().unwrap().claim.clone().unwrap();
    let mut held = f.held.lock().await.take().unwrap();
    f.service.close_connection(&mut held).await;
    assert!(f.service.available(&caller, &id).await.is_ok());
    let mut next = f
        .service
        .open_authorized(&caller, &id, f.ownership.clone())
        .await
        .unwrap();
    assert!(
        f.ownership
            .state
            .lock()
            .unwrap()
            .claim
            .as_ref()
            .unwrap()
            .epoch
            > old.epoch
    );
    f.service.close_connection(&mut held).await;
    f.ownership
        .release_exclusive_sandbox_session(&old)
        .await
        .unwrap();
    next.send(DesktopFrame::Binary(vec![1])).await.unwrap();
    assert!(matches!(
        f.service.available(&caller, &id).await,
        Err(DesktopError::Busy)
    ));
    f.service.close_connection(&mut next).await;
    assert!(f.service.available(&caller, &id).await.is_ok());
    assert_eq!(f.ownership.state.lock().unwrap().releases, 2);
}
