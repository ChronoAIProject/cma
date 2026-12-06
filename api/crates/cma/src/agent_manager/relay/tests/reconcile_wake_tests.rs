use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use axum::{
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    middleware::{from_fn, Next},
    response::Response,
};
use futures_util::FutureExt as _;
use layer2_core::{agent_ownership::OwnershipToken, sandbox_shard_id, SandboxId};
use tokio::time::{timeout, Instant};

use super::cluster_fixture::{cluster, cluster_with_middleware, Instance};
use super::poke_contracts::Lanes;
use super::{client, WakeAfterCommit, WorkKind};
use crate::agent_manager::relay::poke::{recipient, Hint, PATH, RECONCILE_PATH};
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};

async fn configure_router(instance: &Instance) -> (WakeAfterCommit, Lanes, Arc<ShardRouter>) {
    let coordinator = instance.coordinator.clone();
    coordinator.maintain().await.unwrap();
    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    let updates = coordinator.subscribe_membership();
    router
        .replace_membership(&updates.borrow(), Instant::now())
        .unwrap();
    let lanes = std::array::from_fn(|_| Arc::new(tokio::sync::Notify::new()));
    let wake = instance
        .relay
        .install_wake_after_commit(
            DispatchRouting::new(coordinator, router.clone()),
            lanes.clone(),
        )
        .unwrap();
    (wake, lanes, router)
}

async fn wait_for_reconcile_attempt(
    wake: &WakeAfterCommit,
    recipient: &str,
    bucket: u16,
) -> Instant {
    timeout(Duration::from_secs(1), async {
        loop {
            if let (false, Some(until)) = wake.fixture_reconcile_state(recipient, bucket) {
                return until;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

async fn send_reconcile(
    sender: &Instance,
    receiver: &Instance,
    token: &OwnershipToken,
    bucket: u16,
) -> StatusCode {
    let body = serde_json::to_vec(&Hint { shard_id: bucket }).unwrap();
    let headers = sender
        .relay
        .authentication
        .signed_headers(
            &sender.coordinator.instance_id,
            token,
            &Method::POST,
            &Uri::from_static(RECONCILE_PATH),
            HeaderMap::new(),
            &body,
        )
        .unwrap();
    client()
        .post(format!("{}{RECONCILE_PATH}", receiver.address))
        .headers(headers)
        .body(body)
        .send()
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn reconcile_peer_wake_routes_to_owner_coalesces_and_rejects_stale_non_owner() {
    let reconcile_hits = Arc::new(AtomicUsize::new(0));
    let poke_hits = Arc::new(AtomicUsize::new(0));
    let (_, replicas) = cluster_with_middleware(2, Default::default(), {
        let reconcile_hits = reconcile_hits.clone();
        let poke_hits = poke_hits.clone();
        move |router| {
            let reconcile_hits = reconcile_hits.clone();
            let poke_hits = poke_hits.clone();
            router.layer(from_fn(move |request: Request, next: Next| {
                let reconcile_hits = reconcile_hits.clone();
                let poke_hits = poke_hits.clone();
                async move {
                    if request.uri().path() == RECONCILE_PATH {
                        reconcile_hits.fetch_add(1, Ordering::SeqCst);
                    } else if request.uri().path() == PATH {
                        poke_hits.fetch_add(1, Ordering::SeqCst);
                    }
                    next.run(request).await
                }
            }))
        }
    })
    .await;

    let (sender, sender_lanes, sender_router) = configure_router(&replicas[0]).await;
    let (receiver, receiver_lanes, _) = configure_router(&replicas[1]).await;
    let target_id = replicas[1].coordinator.instance_id.clone();
    let receiver_view = receiver.fixture_view().unwrap();
    let sandbox_id = (0..10_000)
        .map(|i| SandboxId(format!("sbx_reconcile_{i}")))
        .find(|id| {
            receiver_view
                .owner_of(sandbox_shard_id(id.as_str()))
                .is_some_and(|owner| owner.instance_id == target_id)
        })
        .expect("a synthetic sandbox hashes to receiver");
    let bucket = sandbox_shard_id(sandbox_id.as_str());
    let receiver_reconcile = receiver.reconciliation_wake();
    let sender_reconcile = sender.reconciliation_wake();

    // 1. Routes to the shard owner and wakes ONLY reconciliation (never WorkKind::ALL).
    sender.reconciliation_committed(&sandbox_id);
    timeout(Duration::from_secs(1), receiver_reconcile.notified())
        .await
        .unwrap();
    assert!(receiver_lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    assert!(receiver
        .lane_notify(WorkKind::WarmPool)
        .notified()
        .now_or_never()
        .is_none());
    assert!(receiver
        .lane_notify(WorkKind::PreparedBuffer)
        .notified()
        .now_or_never()
        .is_none());
    assert!(sender_lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    assert!(sender_reconcile.notified().now_or_never().is_none());
    assert_eq!(reconcile_hits.load(Ordering::SeqCst), 1);
    assert_eq!(poke_hits.load(Ordering::SeqCst), 0);

    // 2. Coalesces pending bursts while outbound is saturated and rate-limits repeats.
    let first_until = wait_for_reconcile_attempt(&sender, &target_id, bucket).await;
    for _ in 0..8 {
        sender.reconciliation_bucket(bucket);
    }
    assert_eq!(
        sender.fixture_reconcile_state(&target_id, bucket),
        (false, Some(first_until))
    );
    tokio::time::sleep_until(first_until).await;

    let outbound = sender.hold_fixture_outbound().await;
    for _ in 0..16 {
        sender.reconciliation_bucket(bucket);
    }
    assert_eq!(
        sender.fixture_reconcile_state(&target_id, bucket),
        (true, None)
    );
    drop(outbound);
    timeout(Duration::from_secs(1), receiver_reconcile.notified())
        .await
        .unwrap();
    let second_until = wait_for_reconcile_attempt(&sender, &target_id, bucket).await;
    assert_eq!(reconcile_hits.load(Ordering::SeqCst), 2);
    assert_eq!(poke_hits.load(Ordering::SeqCst), 0);
    tokio::time::sleep_until(second_until).await;

    // 3. If ownership flips to local before send, deliver_reconcile wakes local reconciliation.
    let outbound = sender.hold_fixture_outbound().await;
    sender.reconciliation_bucket(bucket);
    replicas[1].coordinator.begin_drain().await;
    replicas[0].coordinator.maintain().await.unwrap();
    let updates = replicas[0].coordinator.subscribe_membership();
    sender_router
        .replace_membership(&updates.borrow(), Instant::now())
        .unwrap();
    drop(outbound);
    timeout(Duration::from_secs(1), sender_reconcile.notified())
        .await
        .unwrap();
    assert_eq!(reconcile_hits.load(Ordering::SeqCst), 2);

    // 4. Stale / non-owner / unsigned requests are rejected (409 / 503 / 403) without waking.
    let (_, trio) = cluster(3).await;
    let (victim, victim_lanes, victim_router) = configure_router(&trio[1]).await;
    let victim_reconcile = victim.reconciliation_wake();
    let before = victim.fixture_view().unwrap();
    trio[0].coordinator.begin_drain().await;
    trio[1].coordinator.maintain().await.unwrap();
    let updates = trio[1].coordinator.subscribe_membership();
    victim_router
        .replace_membership(&updates.borrow(), Instant::now())
        .unwrap();
    let after = victim.fixture_view().unwrap();
    let moved = before
        .my_assigned_buckets()
        .iter()
        .copied()
        .find(|bucket| {
            after.owner_of(*bucket).unwrap().instance_id != trio[1].coordinator.instance_id
        })
        .expect("a bucket moves when the lowest-ranked member leaves");
    let moved_token = recipient(before.owner_of(moved).unwrap());
    assert_eq!(
        send_reconcile(&trio[2], &trio[1], &moved_token, moved).await,
        StatusCode::CONFLICT
    );
    assert!(victim_reconcile.notified().now_or_never().is_none());
    assert!(victim_lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));

    // Unsigned request is rejected with 403 without waking.
    assert_eq!(
        client()
            .post(format!("{}{RECONCILE_PATH}", trio[1].address))
            .body(serde_json::to_vec(&Hint { shard_id: moved }).unwrap())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(victim_reconcile.notified().now_or_never().is_none());

    // Drained/unplaced receiver (no current view) rejects with 503 without waking.
    let still_owned = after.my_assigned_buckets()[0];
    let owned_token = recipient(after.owner_of(still_owned).unwrap());
    victim_router.drain();
    assert_eq!(
        send_reconcile(&trio[2], &trio[1], &owned_token, still_owned).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(victim_reconcile.notified().now_or_never().is_none());
}
