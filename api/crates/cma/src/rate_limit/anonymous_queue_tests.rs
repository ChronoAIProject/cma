use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;
use tokio::sync::{watch, Semaphore};

fn queued_router(rate: u32, concurrency: u32) -> (Router, Arc<Semaphore>, Arc<AtomicUsize>) {
    let mut limits = Arc::try_unwrap(local(false, 10, 10)).ok().unwrap();
    limits.anonymous_public = Some(AnonymousPublicBudget::new(
        NonZeroU32::new(rate).unwrap(),
        NonZeroU32::new(concurrency).unwrap(),
    ));
    let limits = Arc::new(limits);
    let released = Arc::new(Semaphore::new(0));
    let entered = Arc::new(AtomicUsize::new(0));
    let handler = {
        let entered = entered.clone();
        let released = released.clone();
        move |ConnectInfo(peer): ConnectInfo<SocketAddr>| async move {
            entered.fetch_add(1, SeqCst);
            released.acquire().await.unwrap().forget();
            peer.ip().to_string()
        }
    };
    let mut app = Router::new();
    for path in public_paths() {
        app = app.route(path, any(handler.clone()));
    }
    (
        app.layer(middleware::from_fn_with_state(limits.clone(), enforce))
            .layer(middleware::from_fn_with_state(limits, admit)),
        released,
        entered,
    )
}

fn visit(peer: u8) -> Request {
    let (method, path) = PUBLIC[usize::from(peer) % PUBLIC.len()];
    let signed_in = (usize::from(peer) + (usize::from(peer) - 1) / PUBLIC.len()).is_multiple_of(2);
    let mut req = request(method, path, peer, signed_in);
    if signed_in {
        req.extensions_mut()
            .insert(AuthenticatedSubject(layer2_core::SubjectId::new(format!(
                "visitor-{peer}"
            ))));
    }
    req
}

#[tokio::test(start_paused = true)]
async fn one_hundred_mixed_visitors_drain_in_order_with_sixteen_active() {
    let (app, released, entered) = queued_router(1200, 16);
    let mut visits = std::collections::VecDeque::new();
    for peer in 1..=100 {
        tokio::task::yield_now().await;
        let mut response = Box::pin(app.clone().oneshot(visit(peer)));
        if let std::task::Poll::Ready(result) = futures_util::poll!(&mut response) {
            panic!(
                "visitor {peer} returned {} before release",
                result.unwrap().status()
            );
        }
        visits.push_back(response);
    }
    assert_eq!(entered.load(SeqCst), 16);
    limited(app.clone().oneshot(visit(101)).await.unwrap()).await;
    for index in 0..100 {
        if index % 16 == 0 {
            tokio::time::advance(Duration::from_millis(400)).await;
        }
        released.add_permits(1);
        let response = visits.pop_front().unwrap().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            to_bytes(response.into_body(), 64).await.unwrap(),
            format!("192.0.2.{}", index + 1)
        );
        // Poll newest first. Only the oldest queued visitor can take the returned slot.
        for visit in visits.iter_mut().rev() {
            tokio::task::yield_now().await;
            assert!(futures_util::poll!(visit).is_pending());
        }
        assert_eq!(entered.load(SeqCst), (17 + index).min(100));
    }
    assert_eq!(entered.load(SeqCst), 100);
}

#[tokio::test(start_paused = true)]
async fn expired_or_withdrawn_visits_never_start_when_a_slot_returns() {
    let (app, released, entered) = queued_router(3, 1);
    let mut active = Box::pin(app.clone().oneshot(visit(1)));
    assert!(futures_util::poll!(&mut active).is_pending());
    let mut expired = Box::pin(app.clone().oneshot(visit(2)));
    assert!(futures_util::poll!(&mut expired).is_pending());
    tokio::time::advance(Duration::from_secs(16)).await;
    let (drain, rx) = watch::channel(false);
    let custody = Arc::new(Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap());
    let mut withdrawn = Box::pin(layer1_public::request_custody::scope_with_drain(
        custody,
        rx,
        app.clone().oneshot(visit(3)),
    ));
    assert!(futures_util::poll!(&mut withdrawn).is_pending());
    drain.send(true).unwrap();
    drop(active);
    limited(expired.await.unwrap()).await;
    assert_eq!(
        withdrawn.await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(entered.load(SeqCst), 1);
    released.add_permits(2);
    for peer in [4, 5] {
        assert_eq!(
            app.clone().oneshot(visit(peer)).await.unwrap().status(),
            200
        );
    }
    limited(app.oneshot(visit(6)).await.unwrap()).await;
}

#[tokio::test(start_paused = true)]
async fn cancellation_returns_active_and_waiting_capacity_without_recharging() {
    let (app, released, entered) = queued_router(2, 1);
    let mut active = Box::pin(app.clone().oneshot(visit(1)));
    assert!(futures_util::poll!(&mut active).is_pending());
    let mut cancelled = Box::pin(app.clone().oneshot(visit(2)));
    assert!(futures_util::poll!(&mut cancelled).is_pending());
    limited(app.clone().oneshot(visit(3)).await.unwrap()).await;
    drop(cancelled);
    let mut successor = Box::pin(app.clone().oneshot(visit(4)));
    assert!(futures_util::poll!(&mut successor).is_pending());
    assert_eq!(entered.load(SeqCst), 1);
    drop(active);
    released.add_permits(1);
    let response = successor.await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        to_bytes(response.into_body(), 64).await.unwrap(),
        "192.0.2.4"
    );
    assert_eq!(entered.load(SeqCst), 2);
    limited(app.oneshot(visit(5)).await.unwrap()).await;
}

#[tokio::test]
async fn queued_visits_still_pay_the_client_budget() {
    let (app, released, entered) = queued_router(1200, 1);
    released.add_permits(9);
    for _ in 0..9 {
        assert_eq!(app.clone().oneshot(visit(1)).await.unwrap().status(), 200);
    }
    let mut tenth = Box::pin(app.clone().oneshot(visit(1)));
    assert!(futures_util::poll!(&mut tenth).is_pending());
    let mut eleventh = Box::pin(app.clone().oneshot(visit(1)));
    assert!(futures_util::poll!(&mut eleventh).is_pending());
    released.add_permits(1);
    assert_eq!(tenth.await.unwrap().status(), 200);
    limited(eleventh.await.unwrap()).await;
    assert_eq!(entered.load(SeqCst), 10);
    released.add_permits(1);
    assert_eq!(app.oneshot(visit(2)).await.unwrap().status(), 200);
}
