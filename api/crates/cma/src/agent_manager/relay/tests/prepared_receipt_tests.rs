//! A lane owner acknowledges a prepared receipt only after its handoff
//! holds it, and until then the sender keeps the exact receipt. Neither HTTP
//! 404, a full window of attempts nor a full owner turns it into a bucket Poke.
use std::sync::{
    atomic::{AtomicU16, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::StatusCode,
    middleware::{from_fn, Next},
    response::{IntoResponse, Response},
    Router,
};
use layer2_core::warm_pool::WarmPoolLane;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use serde_json::Value;
use tokio::time::{timeout, Instant};

use super::cluster_fixture::cluster_with_middleware;
use super::poke_contracts::configure;
use super::Instance;
use crate::agent_manager::relay::poke::{MAX_RELAY_ATTEMPTS, PATH, PREPARED_PATH};
use crate::agent_manager::relay::{WakeAfterCommit, WorkKind};
use crate::store::native_prepared::{
    PreparedCommit, PreparedConsumption, PreparedConsumptionSink, PreparedWake,
};

/// Every request a member's prepared route received and how it answered.
#[derive(Clone, Default)]
struct PreparedRoute {
    /// A status answered before admission; zero lets the real route answer.
    inject: Arc<AtomicU16>,
    answered: Arc<Mutex<Vec<StatusCode>>>,
    receipts: Arc<Mutex<Vec<Value>>>,
    pokes: Arc<AtomicUsize>,
}

impl PreparedRoute {
    fn layer(&self, router: Router) -> Router {
        let route = self.clone();
        router.layer(from_fn(move |request: Request, next: Next| {
            route.clone().observe(request, next)
        }))
    }

    async fn observe(self, request: Request, next: Next) -> Response {
        if request.uri().path() == PATH {
            self.pokes.fetch_add(1, Ordering::SeqCst);
        }
        if request.uri().path() != PREPARED_PATH {
            return next.run(request).await;
        }
        let (parts, body) = request.into_parts();
        let bytes = to_bytes(body, 4096).await.unwrap();
        self.receipts
            .lock()
            .unwrap()
            .push(serde_json::from_slice(&bytes).unwrap());
        let response = match self.inject.load(Ordering::SeqCst) {
            0 => {
                next.run(Request::from_parts(parts, Body::from(bytes)))
                    .await
            }
            status => StatusCode::from_u16(status).unwrap().into_response(),
        };
        self.answered.lock().unwrap().push(response.status());
        response
    }

    fn answered(&self) -> Vec<StatusCode> {
        self.answered.lock().unwrap().clone()
    }

    fn receipts(&self) -> Vec<Value> {
        self.receipts.lock().unwrap().clone()
    }
}

/// Two members around the Agent lane: one that does not own it, the owner,
/// and their instance ids.
struct LanePair {
    sender: WakeAfterCommit,
    owner: WakeAfterCommit,
    sender_id: String,
    owner_id: String,
}

async fn lane_pair(replicas: &[Instance]) -> LanePair {
    let (first, _) = configure(&replicas[0]).await;
    let (second, _) = configure(&replicas[1]).await;
    let bucket = WarmPoolLane::Agent.shard_id();
    let view = first.fixture_view().unwrap();
    let owner_id = view.owner_of(bucket).unwrap().instance_id.clone();
    let first_id = replicas[0].coordinator.instance_id.clone();
    let second_id = replicas[1].coordinator.instance_id.clone();
    if owner_id == second_id {
        LanePair {
            sender: first,
            owner: second,
            sender_id: first_id,
            owner_id,
        }
    } else {
        LanePair {
            sender: second,
            owner: first,
            sender_id: second_id,
            owner_id,
        }
    }
}

async fn routed_pair(route: &PreparedRoute) -> (LanePair, Vec<Instance>) {
    let wrap = route.clone();
    let (_, replicas) =
        cluster_with_middleware(2, Default::default(), move |router| wrap.layer(router)).await;
    (lane_pair(&replicas).await, replicas)
}

fn consumption(id: &str) -> PreparedConsumption {
    PreparedConsumption {
        operation_id: format!("op-{id}"),
        reservation_id: id.into(),
        sandbox_id: id.into(),
        lane: WarmPoolLane::Agent,
        commit: PreparedCommit::Confirmed,
    }
}

/// The receipt for `consumption` once `member` holds it after `attempts` relays.
async fn held_after(
    member: &WakeAfterCommit,
    consumption: &PreparedConsumption,
    attempts: u32,
) -> PreparedWake {
    timeout(Duration::from_secs(1), async {
        loop {
            let held = member.fixture_held_prepared();
            if let Some(wake) = held
                .into_iter()
                .find(|wake| wake.consumption == *consumption && wake.relay_attempts == attempts)
            {
                return wake;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap()
}

/// This thread's count of one prepared receipt outcome.
fn prepared(metrics: &PrometheusHandle, result: &str) -> u64 {
    let series = format!("cma_relay_prepared_wake_total{{result=\"{result}\"}} ");
    metrics
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(series.as_str()))
        .map_or(0, |count| count.trim().parse().unwrap())
}

async fn until_prepared(metrics: &PrometheusHandle, result: &str, count: u64) {
    timeout(Duration::from_secs(1), async {
        while prepared(metrics, result) < count {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_full_prepared_handoff_rejects_and_redelivers_the_same_receipt() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _local = ::metrics::set_default_local_recorder(&recorder);
    let route = PreparedRoute::default();
    let (pair, _replicas) = routed_pair(&route).await;
    let bucket = WarmPoolLane::Agent.shard_id();
    pair.owner.fixture_fill_prepared(WarmPoolLane::Agent);
    let roster = pair.owner.fixture_held_prepared();
    let overflow = consumption("rsv-overflow");
    PreparedConsumptionSink::committed(&pair.sender, overflow.clone());

    // The full owner answers 429 and holds nothing new; nothing is delivered.
    let kept = held_after(&pair.sender, &overflow, 1).await;
    assert_eq!(route.answered(), [StatusCode::TOO_MANY_REQUESTS]);
    assert_eq!(pair.owner.fixture_held_prepared(), roster);
    assert_eq!(prepared(&metrics, "handoff_full"), 1);
    assert_eq!(prepared(&metrics, "received"), 0);
    assert_eq!(prepared(&metrics, "delivered"), 0);
    assert_eq!(kept.relay_retry_at, None);

    // Once the owner drains, the sender's next pass delivers the same receipt.
    let drained = pair.owner.prepared_pickup(&[bucket]);
    assert_eq!(drained.consumptions.len(), roster.len());
    let woken = pair.owner.lane_notify(WorkKind::PreparedBuffer);
    assert!(pair.sender.prepared_pickup(&[]).consumptions.is_empty());
    timeout(Duration::from_secs(1), woken.notified())
        .await
        .unwrap();
    let pickup = pair.owner.prepared_pickup(&[bucket]);
    assert_eq!(pickup.consumptions.len(), 1);
    let delivered = &pickup.consumptions[0];
    assert_eq!(delivered.consumption, overflow);
    assert_eq!(delivered.wake_id, kept.wake_id);
    assert_eq!(
        delivered.origin.relayed_by.as_deref(),
        Some(pair.sender_id.as_str())
    );
    assert_eq!(delivered.origin.committed_mono_ns, None);
    assert_eq!(
        route.answered(),
        [StatusCode::TOO_MANY_REQUESTS, StatusCode::NO_CONTENT]
    );
    until_prepared(&metrics, "delivered", 1).await;
    assert_eq!(prepared(&metrics, "received"), 1);
    assert!(pair.sender.fixture_held_prepared().is_empty());
    let receipts = route.receipts();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0], receipts[1]);
    assert_eq!(route.pokes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_receipt_neither_owner_nor_sender_can_hold_is_abandoned_by_identity() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _local = ::metrics::set_default_local_recorder(&recorder);
    let route = PreparedRoute::default();
    let (pair, _replicas) = routed_pair(&route).await;
    pair.owner.fixture_fill_prepared(WarmPoolLane::Agent);
    pair.sender.fixture_fill_prepared(WarmPoolLane::Agent);
    let owner_roster = pair.owner.fixture_held_prepared();
    let sender_roster = pair.sender.fixture_held_prepared();
    PreparedConsumptionSink::committed(&pair.sender, consumption("rsv-lost"));

    // Refused by the owner and with no room to keep it, the receipt is
    // abandoned; it is never acknowledged or credited as delivered.
    until_prepared(&metrics, "abandoned", 1).await;
    assert_eq!(route.answered(), [StatusCode::TOO_MANY_REQUESTS]);
    assert_eq!(prepared(&metrics, "delivered"), 0);
    assert_eq!(prepared(&metrics, "received"), 0);
    assert_eq!(pair.owner.fixture_held_prepared(), owner_roster);
    assert_eq!(pair.sender.fixture_held_prepared(), sender_roster);
    assert_eq!(route.pokes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn prepared_relay_preserves_receipt_on_404_and_retry_exhaustion() {
    for (error, failed_attempts) in [
        (StatusCode::NOT_FOUND, 1),
        (StatusCode::SERVICE_UNAVAILABLE, MAX_RELAY_ATTEMPTS),
    ] {
        let route = PreparedRoute::default();
        route.inject.store(error.as_u16(), Ordering::SeqCst);
        let (pair, _replicas) = routed_pair(&route).await;
        let (sender, owner) = (&pair.sender, &pair.owner);
        let bucket = WarmPoolLane::Agent.shard_id();
        let woken = owner.lane_notify(WorkKind::PreparedBuffer);
        let committed = consumption("rsv-prepared");
        PreparedConsumptionSink::committed(sender, committed.clone());

        // Every refused attempt returns the same receipt to the sender.
        let mut wake_id = String::new();
        for attempt in 1..=failed_attempts {
            if attempt > 1 {
                assert!(sender.prepared_pickup(&[]).consumptions.is_empty());
            }
            let wake = held_after(sender, &committed, attempt).await;
            if attempt == 1 {
                wake_id = wake.wake_id.clone();
                assert!(!wake_id.is_empty());
            }
            assert_eq!(wake.wake_id, wake_id);
        }
        assert_eq!(route.pokes.load(Ordering::SeqCst), 0);
        assert_eq!(
            sender.fixture_poke_state(&pair.owner_id, bucket),
            (false, None)
        );
        assert!(owner.fixture_held_prepared().is_empty());

        if failed_attempts == MAX_RELAY_ATTEMPTS {
            // The full window ends in a cooldown: a pass keeps the receipt
            // and sends nothing until it ends.
            assert!(sender.prepared_pickup(&[]).consumptions.is_empty());
            let held = sender.fixture_held_prepared();
            assert_eq!(held.len(), 1);
            assert_eq!(held[0].wake_id, wake_id);
            assert_eq!(held[0].relay_attempts, MAX_RELAY_ATTEMPTS);
            assert!(held[0].relay_retry_at.unwrap() > Instant::now());
            assert_eq!(route.receipts().len(), MAX_RELAY_ATTEMPTS as usize);
            sender.fixture_expire_prepared_retry(&wake_id);
        }

        route.inject.store(0, Ordering::SeqCst);
        assert!(sender.prepared_pickup(&[]).consumptions.is_empty());
        timeout(Duration::from_secs(1), woken.notified())
            .await
            .unwrap();
        let pickup = owner.prepared_pickup(&[bucket]);
        assert_eq!(pickup.consumptions.len(), 1);
        let recovered = &pickup.consumptions[0];
        assert_eq!(recovered.consumption, committed);
        assert_eq!(recovered.wake_id, wake_id);
        assert_eq!(
            recovered.origin.relayed_by.as_deref(),
            Some(pair.sender_id.as_str())
        );
        assert_eq!(recovered.origin.committed_mono_ns, None);
        assert!(owner.prepared_pickup(&[bucket]).consumptions.is_empty());

        // Each attempt carried the identical receipt; no bucket Poke stood in.
        let sends = route.receipts();
        assert_eq!(sends.len(), failed_attempts as usize + 1);
        let original = &sends[0];
        assert!(sends.iter().all(|payload| payload == original));
        assert_eq!(original["wake_id"].as_str(), Some(wake_id.as_str()));
        assert_eq!(
            original["origin_pod"].as_str(),
            Some(recovered.origin.pod.as_str())
        );
        assert_eq!(
            original["origin_pod_uid"].as_str(),
            Some(recovered.origin.pod_uid.as_str())
        );
        assert_eq!(
            original["origin_incarnation"].as_str(),
            Some(recovered.origin.incarnation.as_str())
        );
        assert_eq!(
            original["committed_at_ms"].as_i64(),
            Some(recovered.origin.committed_at_ms)
        );
        assert_eq!(route.pokes.load(Ordering::SeqCst), 0);
        assert_eq!(
            sender.fixture_poke_state(&pair.owner_id, bucket),
            (false, None)
        );

        // A lane owner takes a receipt at the cap at once, without a relay.
        let mut capped = PreparedWake::new(consumption("rsv-capped"));
        capped.relay_attempts = MAX_RELAY_ATTEMPTS;
        capped.relay_retry_at = Some(Instant::now() + Duration::from_secs(30));
        owner.fixture_hold_prepared(capped.clone());
        let pickup = owner.prepared_pickup(&[bucket]);
        assert_eq!(pickup.consumptions, [capped]);
        assert_eq!(route.receipts().len(), failed_attempts as usize + 1);
    }
}
