use super::{cluster, poke_contracts::install_registered_router, Instance};
use crate::agent_manager::relay::poke::{recipient, serve, Hint, PATH};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use futures_util::FutureExt;
use layer2_core::agent_ownership::OwnershipToken;
use tokio::time::Instant;

fn signed_hint(sender: &Instance, token: &OwnershipToken, shard_id: u16) -> Request {
    let body = serde_json::to_vec(&Hint { shard_id }).unwrap();
    let mut request = Request::post(PATH).body(Body::from(body.clone())).unwrap();
    *request.headers_mut() = sender
        .relay
        .authentication
        .signed_headers(
            &sender.coordinator.instance_id,
            token,
            &Method::POST,
            &Uri::from_static(PATH),
            HeaderMap::new(),
            &body,
        )
        .unwrap();
    request
}

#[tokio::test(start_paused = true)]
async fn first_signed_hint_waits_for_registration_and_current_placement_once() {
    // Registration is sequential. The incumbent still sees only itself.
    let (_, replicas) = cluster(2).await;
    let (old, new) = (&replicas[0], &replicas[1]);
    let (receiver, lanes, router) = install_registered_router(old);
    let (sender, _, _) = install_registered_router(new);
    let before = receiver.fixture_view().unwrap();
    let joined = sender.fixture_view().unwrap();
    let moved = joined.my_assigned_buckets()[0];
    let kept = before
        .my_assigned_buckets()
        .iter()
        .copied()
        .find(|&bucket| joined.owner_of(bucket).unwrap().instance_id == old.coordinator.instance_id)
        .unwrap();
    let token = recipient(before.owner_of(kept).unwrap());
    let send = |request| serve(State(old.relay.clone()), request);
    let first = signed_hint(new, &token, kept);
    let mut replay = signed_hint(new, &token, kept);
    *replay.headers_mut() = first.headers().clone();
    let mut accepted = Box::pin(send(first));
    let mut redirected = Box::pin(send(signed_hint(new, &token, moved)));
    assert_eq!(accepted.as_mut().now_or_never(), None);
    assert!(redirected.as_mut().now_or_never().is_none());
    assert_eq!(send(replay).await, StatusCode::FORBIDDEN);
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_some());
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_none());
    old.coordinator.refresh_membership_view().await.unwrap();
    assert!(accepted.as_mut().now_or_never().is_none());
    let updates = old.coordinator.subscribe_membership();
    router
        .replace_membership(&updates.borrow(), Instant::now())
        .unwrap();
    assert_eq!(redirected.await, StatusCode::CONFLICT);
    assert!(lanes[0].notified().now_or_never().is_none());
    assert_eq!(accepted.await, StatusCode::NO_CONTENT);
    assert!(lanes[0].notified().now_or_never().is_some());
    assert_eq!(
        send(signed_hint(new, &token, kept)).now_or_never(),
        Some(StatusCode::NO_CONTENT)
    );
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_none());
}

#[tokio::test]
async fn a_joining_replica_can_wake_the_first_command_without_a_startup_hint() {
    let (_, replicas) = cluster(5).await;
    let (old, new) = (&replicas[0], &replicas[4]);
    let (receiver, _, router) = install_registered_router(old);
    let (sender, _, _) = install_registered_router(new);
    let admitted = std::sync::Arc::new(tokio::sync::Notify::new());
    receiver.attach_command_admitted(admitted.clone());
    let view = sender.fixture_view().unwrap();
    let sandbox = (0..10_000)
        .map(|index| layer2_core::SandboxId(format!("sbx-first-command-{index}")))
        .find(|id| {
            view.owner_of(layer2_core::sandbox_shard_id(id.as_str()))
                .is_some_and(|owner| owner.instance_id == old.coordinator.instance_id)
        })
        .unwrap();
    assert!(old.coordinator.is_ready() && new.coordinator.is_ready());
    assert!(admitted.notified().now_or_never().is_none());

    // The first real hint can arrive before the membership change stream.
    sender.command_committed(&sandbox);
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        old.coordinator.membership_refresh_requested().await;
        assert!(admitted.notified().now_or_never().is_none());
        old.coordinator.refresh_membership_view().await.unwrap();
        router
            .replace_membership(
                &old.coordinator.subscribe_membership().borrow(),
                Instant::now(),
            )
            .unwrap();
        admitted.notified().await;
    })
    .await
    .unwrap();
    assert!(admitted.notified().now_or_never().is_none());
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_sender_cannot_wake_an_incumbent_or_block_it_indefinitely() {
    let (_, replicas) = cluster(2).await;
    let (old, new) = (&replicas[0], &replicas[1]);
    let (receiver, lanes, _) = install_registered_router(old);
    let view = receiver.fixture_view().unwrap();
    let bucket = view.my_assigned_buckets()[0];
    let token = recipient(view.owner_of(bucket).unwrap());
    let start = Instant::now();
    let status = serve(State(old.relay.clone()), signed_hint(new, &token, bucket)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(start.elapsed() < std::time::Duration::from_millis(90));
    assert!(lanes[0].notified().now_or_never().is_none());
}

#[tokio::test(start_paused = true)]
async fn concurrent_joins_share_one_refresh_and_cancelled_hints_release_capacity() {
    let (_, replicas) = cluster(3).await;
    let old = &replicas[0];
    let (receiver, _, router) = install_registered_router(old);
    let (sender, _, _) = install_registered_router(&replicas[2]);
    let joined = sender.fixture_view().unwrap();
    let view = receiver.fixture_view().unwrap();
    let bucket = view
        .my_assigned_buckets()
        .iter()
        .copied()
        .find(|&bucket| joined.owner_of(bucket).unwrap().instance_id == old.coordinator.instance_id)
        .unwrap();
    let token = recipient(view.owner_of(bucket).unwrap());
    let send = |i: usize| {
        serve(
            State(old.relay.clone()),
            signed_hint(&replicas[i], &token, bucket),
        )
    };
    assert_eq!(send(0).now_or_never(), Some(StatusCode::FORBIDDEN));
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_none());
    for _ in 0..32 {
        assert_eq!(send(1).now_or_never(), None);
    }
    let mut pending = Vec::new();
    for i in 0..16 {
        let mut hint = Box::pin(send(1 + i % 2));
        assert_eq!(hint.as_mut().now_or_never(), None);
        pending.push(hint);
    }
    assert_eq!(send(1).now_or_never(), Some(StatusCode::TOO_MANY_REQUESTS));
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_some());
    assert!(old
        .coordinator
        .membership_refresh_requested()
        .now_or_never()
        .is_none());
    old.coordinator.refresh_membership_view().await.unwrap();
    router
        .replace_membership(
            &old.coordinator.subscribe_membership().borrow(),
            Instant::now(),
        )
        .unwrap();
    for hint in pending {
        assert_eq!(hint.now_or_never(), Some(StatusCode::NO_CONTENT));
    }
    assert_eq!(send(2).now_or_never(), Some(StatusCode::NO_CONTENT));
}

#[tokio::test(start_paused = true)]
async fn a_superseded_placement_cannot_finish_a_waiting_hint() {
    let (_, replicas) = cluster(3).await;
    let (old, leaving, new) = (&replicas[0], &replicas[1], &replicas[2]);
    let (receiver, lanes, router) = install_registered_router(old);
    let view = receiver.fixture_view().unwrap();
    let bucket = view.my_assigned_buckets()[0];
    let token = recipient(view.owner_of(bucket).unwrap());
    let mut request = Box::pin(serve(
        State(old.relay.clone()),
        signed_hint(new, &token, bucket),
    ));
    assert_eq!(request.as_mut().now_or_never(), None);
    let updates = old.coordinator.subscribe_membership();
    old.coordinator.refresh_membership_view().await.unwrap();
    let delayed = updates.borrow().clone();
    leaving.coordinator.begin_drain().await;
    old.coordinator.refresh_membership_view().await.unwrap();
    router.replace_membership(&delayed, Instant::now()).unwrap();
    assert_eq!(request.as_mut().now_or_never(), None);
    assert!(lanes[0].notified().now_or_never().is_none());
    router
        .replace_membership(&updates.borrow(), Instant::now())
        .unwrap();
    assert_eq!(request.await, StatusCode::NO_CONTENT);
    assert!(lanes[0].notified().now_or_never().is_some());
}

#[tokio::test(start_paused = true)]
async fn a_joining_sender_that_drains_before_confirmation_cannot_wake_the_receiver() {
    let (_, replicas) = cluster(2).await;
    let (old, new) = (&replicas[0], &replicas[1]);
    let (receiver, lanes, router) = install_registered_router(old);
    let view = receiver.fixture_view().unwrap();
    let bucket = view.my_assigned_buckets()[0];
    let token = recipient(view.owner_of(bucket).unwrap());
    let mut request = Box::pin(serve(
        State(old.relay.clone()),
        signed_hint(new, &token, bucket),
    ));
    assert_eq!(request.as_mut().now_or_never(), None);
    new.coordinator.begin_drain().await;
    old.coordinator.refresh_membership_view().await.unwrap();
    router
        .replace_membership(
            &old.coordinator.subscribe_membership().borrow(),
            Instant::now(),
        )
        .unwrap();
    assert_eq!(request.await, StatusCode::FORBIDDEN);
    assert!(lanes[0].notified().now_or_never().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_receiver_that_drains_during_refresh_cannot_accept_the_waiting_hint() {
    let (_, replicas) = cluster(2).await;
    let (old, new) = (&replicas[0], &replicas[1]);
    let (receiver, lanes, router) = install_registered_router(old);
    let view = receiver.fixture_view().unwrap();
    let bucket = view.my_assigned_buckets()[0];
    let token = recipient(view.owner_of(bucket).unwrap());
    let mut request = Box::pin(serve(
        State(old.relay.clone()),
        signed_hint(new, &token, bucket),
    ));
    assert_eq!(request.as_mut().now_or_never(), None);
    old.coordinator.begin_drain().await;
    router.drain();
    assert_eq!(request.await, StatusCode::SERVICE_UNAVAILABLE);
    assert!(lanes[0].notified().now_or_never().is_none());
}
