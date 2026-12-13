use super::*;
use crate::startup::recovery::{gate::Generation, Dependency, PRESTOP_LIMIT};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, StatusCode},
    routing::get,
    Router,
};
use futures_util::poll;
use std::sync::Arc;
use tokio::{sync::Notify, time::advance};
use tower::ServiceExt;

async fn publish(
    gate: &Gate,
    manager: Option<Arc<crate::agent_manager::AgentManager>>,
) -> Dependency {
    let dependency = Dependency::default();
    dependency.checked(Instant::now(), true);
    let routes = Router::new()
        .route("/ready", get(|| async { StatusCode::OK }))
        .route("/readyz", get(|| async { StatusCode::OK }))
        .route(
            "/auth/session",
            get(|headers: HeaderMap| async move {
                tokio::task::yield_now().await;
                if headers.contains_key("x-fixture-user") {
                    StatusCode::OK
                } else {
                    StatusCode::UNAUTHORIZED
                }
            }),
        );
    let (router, _) =
        crate::agent_manager::shard_router::DispatchRouting::standalone("fixture".into());
    let generation = Generation::new(routes, manager, None, Some(dependency.clone()))
        .with_execution((1, std::time::Instant::now()), router);
    assert!(gate.publish(generation));
    assert_eq!(status(gate, "/readyz", true).await, StatusCode::OK);
    dependency
}

async fn status(gate: &Gate, path: &str, authenticated: bool) -> StatusCode {
    let mut req = Request::builder().uri(path);
    if authenticated {
        req = req.header("x-fixture-user", "fixture");
    }
    gate.router()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test(start_paused = true)]
async fn only_signed_local_drain_withdraws_and_waits_for_confirmation() {
    use crate::agent_manager::relay::{process_drain, signed_drain_headers, DRAIN};
    use axum::extract::ConnectInfo;
    use std::net::{Ipv4Addr, SocketAddr};
    let gate = Gate::new();
    publish(&gate, None).await;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"drain-fixture");
    let owner = gate.clone();
    let control = process_drain(key.clone(), move || {
        let owner = owner.clone();
        Box::pin(async move { owner.drain().await })
    });
    let request = |headers, ip| {
        let mut req = Request::post(DRAIN)
            .extension(ConnectInfo(SocketAddr::from((ip, 1000))))
            .body(Body::empty())
            .unwrap();
        *req.headers_mut() = headers;
        control.clone().oneshot(req)
    };
    let local = Ipv4Addr::LOCALHOST;
    let signed = signed_drain_headers(key).unwrap();
    for denied in [
        request(HeaderMap::new(), local),
        request(signed.clone(), Ipv4Addr::UNSPECIFIED),
    ] {
        assert_eq!(denied.await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(status(&gate, "/readyz", true).await, StatusCode::OK);
    }
    let drain = request(signed, local);
    tokio::pin!(drain);
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(
        status(&gate, "/readyz", true).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(!gate.stopping());
    advance(PROPAGATION).await;
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(gate.stop_cause(), Some(DrainCause::PreStop));
    gate.drained(&Ok(()));
    assert_eq!(drain.await.unwrap().status(), StatusCode::NO_CONTENT);
}

#[tokio::test(start_paused = true)]
async fn simultaneous_takeover_keeps_normal_authorization_and_one_deadline() {
    let old = Gate::new();
    let new = Gate::new();
    publish(&old, None).await;
    publish(&new, None).await;
    let start = Instant::now();
    let first = old.drain();
    tokio::pin!(first);
    assert!(poll!(&mut first).is_pending());
    assert_eq!(status(&old, "/auth/session", true).await, StatusCode::OK);
    for probe in ["/ready", "/readyz"] {
        assert_eq!(
            status(&old, probe, true).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(status(&new, probe, true).await, StatusCode::OK);
    }
    advance(PROPAGATION / 2).await;
    let duplicate = old.drain();
    tokio::pin!(duplicate);
    assert!(poll!(&mut duplicate).is_pending());
    assert_eq!(
        status(&old, "/auth/session", false).await,
        StatusCode::UNAUTHORIZED
    );
    futures_util::future::join_all((0..100).map(|_| async {
        for gate in [&old, &new] {
            assert_eq!(status(gate, "/auth/session", true).await, StatusCode::OK);
        }
    }))
    .await;
    advance(PROPAGATION / 2).await;
    // A delayed timer poll cannot extend the admission window.
    assert_eq!(
        status(&old, "/auth/session", true).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(poll!(&mut duplicate).is_pending());
    assert_eq!(old.stop_deadline(), Some(start + PRESTOP_LIMIT));
    assert_eq!(status(&new, "/auth/session", true).await, StatusCode::OK);
    assert!(first.await.is_err());
    assert!(duplicate.await.is_err());
    assert_eq!(Instant::now(), start + PRESTOP_LIMIT);
}

#[tokio::test(start_paused = true)]
async fn cancellation_closes_admission_and_an_earlier_probe_cannot_reopen_it() {
    let gate = Gate::new();
    let release = Arc::new(Notify::new());
    let signal = release.clone();
    let routes = Router::new().route(
        "/ready",
        get(move || async move {
            signal.notified().await;
            StatusCode::OK
        }),
    );
    let generation = Generation::new(routes, None, None, None);
    generation.ready_observed.store(true, Ordering::Relaxed);
    assert!(gate.publish(generation.clone()));
    let probe = status(&gate, "/ready", true);
    tokio::pin!(probe);
    assert!(poll!(&mut probe).is_pending());
    {
        let drain = gate.drain();
        tokio::pin!(drain);
        assert!(poll!(&mut drain).is_pending());
        release.notify_one();
        assert_eq!(probe.await, StatusCode::SERVICE_UNAVAILABLE);
    }
    assert!(gate.stopping());
    assert!(*generation.draining.borrow());
    assert!(!gate.publish(generation));
}

#[tokio::test(start_paused = true)]
async fn unavailable_store_preempts_propagation_and_cannot_reopen_admission() {
    for before in [true, false] {
        let gate = Gate::new();
        let dependency = publish(&gate, None).await;
        advance(Duration::from_millis(1)).await;
        if before {
            dependency.connectivity_lost();
        }
        let drain = gate.drain();
        tokio::pin!(drain);
        assert!(poll!(&mut drain).is_pending());
        assert_eq!(gate.stopping(), before);
        dependency.connectivity_lost();
        assert_eq!(
            status(&gate, "/auth/session", true).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(gate.stopping());
        dependency.checked(Instant::now(), true);
        assert!(dependency.available());
        assert_eq!(
            status(&gate, "/auth/session", true).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        gate.drained(&Ok(()));
        drain.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn withdrawal_or_shutdown_closes_immediately_during_propagation() {
    for shutdown in [true, false] {
        let gate = Gate::new();
        publish(&gate, None).await;
        let start = Instant::now();
        let drain = gate.drain();
        tokio::pin!(drain);
        assert!(poll!(&mut drain).is_pending());
        advance(PROPAGATION / 2).await;
        if shutdown {
            gate.close();
            assert_eq!(gate.stop_cause(), Some(DrainCause::Shutdown));
        } else {
            gate.withdraw();
        }
        assert_eq!(gate.stop_deadline(), Some(start + PRESTOP_LIMIT));
        assert!(!gate.publish(Generation::new(Router::new(), None, None, None)));
        gate.drained(&Ok(()));
        drain.await.unwrap();
        assert_eq!(start.elapsed(), PROPAGATION / 2);
    }
}

#[tokio::test(start_paused = true)]
async fn expired_membership_refuses_traffic_inside_propagation() {
    use layer2_core::{
        agent_ownership::{
            test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, DEFAULT_LEASE_MS,
            PROTOCOL_VERSION,
        },
        sandbox::store::InMemorySandboxStore,
    };
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let manager = crate::agent_manager::AgentManager::for_test(
        coordinator.clone(),
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(crate::sandbox::LiveAgentRegistry::default()),
    );
    let gate = Gate::new();
    let dependency = publish(&gate, Some(manager)).await;
    advance(Duration::from_millis(DEFAULT_LEASE_MS) - PROPAGATION / 2).await;
    dependency.checked(Instant::now(), true);
    let drain = gate.drain();
    tokio::pin!(drain);
    assert!(poll!(&mut drain).is_pending());
    assert_eq!(status(&gate, "/auth/session", true).await, StatusCode::OK);
    advance(PROPAGATION / 2).await;
    assert!(coordinator.membership_expired());
    assert_eq!(
        status(&gate, "/auth/session", true).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(gate.stopping());
}
