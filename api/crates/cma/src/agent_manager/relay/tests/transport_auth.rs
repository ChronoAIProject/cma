//! Transport-only fixtures inject a policy; public_access tests exercise real policy.
use super::*;
use layer2_core::resource_access::{
    CallerContext, CredentialContext, CredentialSource, ResourceActor,
};

pub(super) struct TransportPolicy(pub(super) layer2_core::SubjectId);
#[async_trait::async_trait]
impl public_access::PublicAuthorization for TransportPolicy {
    async fn authorize(
        &self,
        request: public_access::PublicRequest<'_>,
    ) -> Result<
        Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>,
        public_access::PublicRefusal,
    > {
        if request.context.caller.subject == self.0 {
            Ok(None)
        } else {
            Err(StatusCode::UNAUTHORIZED.into())
        }
    }
}

pub(super) async fn test_auth(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if request
        .headers()
        .get("authorization")
        .is_some_and(|value| value == "Bearer synthetic-authorized")
    {
        let subject = layer2_core::SubjectId::new("synthetic-caller");
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(subject.clone()));
        request.extensions_mut().insert(CallerContext {
            credential_source: CredentialSource::Retained,
            caller: layer2_core::Caller::new(
                subject.clone(),
                crate::auth::AuthState::trusted_authorization(),
            ),
            credential: CredentialContext {
                issuer: "fixture".into(),
                subject: subject.clone(),
                credential_id: "transport".into(),
            },
            actor: ResourceActor::Human { subject },
            memberships: Vec::new(),
        });
    }
    next.run(request).await
}

pub(crate) fn install_fixture_policy(relay: &Relay, subject: layer2_core::SubjectId) {
    assert!(relay
        .public_access
        .set(Arc::new(TransportPolicy(subject)))
        .is_ok());
}

pub(crate) fn with_fixture_ingress_audit(router: Router, relay: &Arc<Relay>) -> Router {
    use crate::activity::{
        ingress::{audit, Admission},
        ActivityRecorder,
    };
    use layer2_core::{
        ActivityQuery, ActivityRecord, ActivityService, ActivityStore, Page, StoreError,
    };

    struct AuditStore;
    #[async_trait::async_trait]
    impl ActivityStore for AuditStore {
        async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            Ok(())
        }

        async fn identify_attempt(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            Ok(())
        }

        async fn finish_attempt(
            &self,
            _: &layer2_core::ActivityId,
            _: &layer2_core::ActivityOutcome,
            _: u16,
        ) -> Result<(), StoreError> {
            Ok(())
        }

        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            Ok(Page::new(Vec::new(), None))
        }
    }

    let recorder = ActivityRecorder::new(ActivityService::new(Arc::new(AuditStore)));
    router.layer(axum::middleware::from_fn_with_state(
        Admission::new(&recorder, Some(relay)),
        audit,
    ))
}

pub(in crate::agent_manager::relay) mod poke_contracts {
    use super::*;
    use crate::agent_manager::relay::poke::{recipient, Hint, PATH};
    use crate::agent_manager::{
        relay::tests::{cluster, Instance},
        shard_router::{DispatchRouting, ShardRouter},
    };
    use futures_util::FutureExt as _;
    use layer2_core::SHARD_BUCKET_COUNT;
    use tokio::{
        sync::Notify,
        time::{timeout, Instant},
    };

    pub(in crate::agent_manager::relay) type Lanes = [Arc<Notify>; 4];

    pub(in crate::agent_manager::relay) async fn configure(
        instance: &Instance,
    ) -> (WakeAfterCommit, Lanes) {
        let (wake, lanes, _) = configure_router(instance).await;
        (wake, lanes)
    }

    async fn configure_router(instance: &Instance) -> (WakeAfterCommit, Lanes, Arc<ShardRouter>) {
        instance.coordinator.maintain().await.unwrap();
        install_registered_router(instance)
    }

    pub(in crate::agent_manager::relay) fn install_registered_router(
        instance: &Instance,
    ) -> (WakeAfterCommit, Lanes, Arc<ShardRouter>) {
        let coordinator = instance.coordinator.clone();
        let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
        let updates = coordinator.subscribe_membership();
        router
            .replace_membership(&updates.borrow(), Instant::now())
            .unwrap();
        let lanes = std::array::from_fn(|_| Arc::new(Notify::new()));
        let wake = instance
            .relay
            .install_wake_after_commit(
                DispatchRouting::new(coordinator, router.clone()),
                lanes.clone(),
            )
            .unwrap();
        (wake, lanes, router)
    }

    #[tokio::test]
    async fn signed_poke_wakes_remote_lanes() {
        let (_, replicas) = cluster(2).await;
        let (sender, sender_lanes) = configure(&replicas[0]).await;
        let (receiver, receiver_lanes) = configure(&replicas[1]).await;
        let receiver_warm_pool = receiver.lane_notify(WorkKind::WarmPool);
        let receiver_prepared = receiver.lane_notify(WorkKind::PreparedBuffer);
        let target = receiver.fixture_view().unwrap();
        let bucket = target.my_assigned_buckets()[0];
        let owner = target.owner_of(bucket).unwrap();
        sender.committed_bucket(bucket, WorkKind::Sandbox);
        for lane in &receiver_lanes {
            timeout(Duration::from_secs(1), lane.notified())
                .await
                .unwrap();
        }
        timeout(Duration::from_secs(1), receiver_warm_pool.notified())
            .await
            .unwrap();
        assert!(
            receiver_prepared.notified().now_or_never().is_none(),
            "generic /poke must not wake PreparedBuffer into spurious Relay passes"
        );
        assert!(sender_lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));

        let probe = |body: &[u8], proof: OwnershipToken| {
            let headers = replicas[0]
                .relay
                .authentication
                .signed_headers(
                    &replicas[0].coordinator.instance_id,
                    &proof,
                    &Method::POST,
                    &Uri::from_static(PATH),
                    HeaderMap::new(),
                    body,
                )
                .unwrap();
            (
                peer_client()
                    .build()
                    .unwrap()
                    .post(format!("{}{PATH}", replicas[1].address))
                    .headers(headers),
                body.to_vec(),
            )
        };
        let body = serde_json::to_vec(&Hint { shard_id: bucket }).unwrap();
        let mut wrong = recipient(owner);
        wrong.instance_id = replicas[0].coordinator.instance_id.clone();
        let bad_bucket = serde_json::to_vec(&Hint {
            shard_id: SHARD_BUCKET_COUNT,
        })
        .unwrap();
        for (body, proof, expected) in [
            (body.as_slice(), wrong, StatusCode::FORBIDDEN),
            (
                bad_bucket.as_slice(),
                recipient(owner),
                StatusCode::BAD_REQUEST,
            ),
            (b"{}", recipient(owner), StatusCode::BAD_REQUEST),
        ] {
            let (request, payload) = probe(body, proof);
            let response = request.body(payload).send().await.unwrap();
            assert_eq!(response.status(), expected);
            assert!(receiver_lanes
                .iter()
                .all(|lane| lane.notified().now_or_never().is_none()));
        }
        let (request, payload) = probe(&body, recipient(owner));
        let request = request.body(payload);
        let replay = request.try_clone().unwrap();
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(replay.send().await.unwrap().status(), StatusCode::FORBIDDEN);
        for lane in &receiver_lanes {
            assert!(lane.notified().now_or_never().is_some());
            assert!(lane.notified().now_or_never().is_none());
        }
        assert!(receiver_warm_pool.notified().now_or_never().is_some());
        assert!(receiver_warm_pool.notified().now_or_never().is_none());
        assert!(receiver_prepared.notified().now_or_never().is_none());
    }

    #[tokio::test]
    async fn valkey_hint_wakes_only_current_discovery_lanes_and_refuses_after_drain() {
        use cma_kit_redis::{WakeConfig, WakeEvent};

        let (_, replicas) = cluster(2).await;
        let (other, _) = configure(&replicas[0]).await;
        let (receiver, lanes) = configure(&replicas[1]).await;
        let config = || WakeConfig::parse("redis://127.0.0.1:6380", "wake-test").unwrap();
        let _driver = receiver
            .install_valkey(config())
            .expect("distributed wake installs the Valkey driver");
        assert!(receiver.install_valkey(config()).is_none());
        let own = receiver.fixture_view().unwrap().my_assigned_buckets()[0];
        let foreign = other.fixture_view().unwrap().my_assigned_buckets()[0];
        let command = Arc::new(Notify::new());
        let warm = receiver.lane_notify(WorkKind::WarmPool);
        let prepared = receiver.lane_notify(WorkKind::PreparedBuffer);
        receiver.attach_command_admitted(command.clone());

        receiver.receive_valkey(WakeEvent::Discovery(foreign));
        assert!(lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));
        assert!(command.notified().now_or_never().is_none());
        assert!(warm.notified().now_or_never().is_none());
        assert!(prepared.notified().now_or_never().is_none());

        receiver.receive_valkey(WakeEvent::Discovery(own));
        for lane in &lanes {
            assert!(lane.notified().now_or_never().is_some());
        }
        assert!(command.notified().now_or_never().is_some());
        assert!(warm.notified().now_or_never().is_some());
        assert!(prepared.notified().now_or_never().is_none());

        receiver
            .drain(Instant::now() + Duration::from_secs(1))
            .await
            .unwrap();
        receiver.receive_valkey(WakeEvent::Discovery(own));
        receiver.receive_valkey(WakeEvent::Subscribed);
        assert!(lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));
        assert!(command.notified().now_or_never().is_none());
        assert!(warm.notified().now_or_never().is_none());
        assert!(prepared.notified().now_or_never().is_none());
    }

    async fn wait_for_attempt(wake: &WakeAfterCommit, recipient: &str, bucket: u16) -> Instant {
        timeout(Duration::from_secs(1), async {
            loop {
                if let (false, Some(until)) = wake.fixture_poke_state(recipient, bucket) {
                    return until;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn completed_pokes_are_rate_limited_and_queued_pokes_keep_their_network_budget() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let stalled = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(Notify::new());
        let (_, replicas) = cluster_with_middleware(2, Default::default(), |router| {
            let stalled = stalled.clone();
            let entered = entered.clone();
            router.layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let stalled = stalled.clone();
                    let entered = entered.clone();
                    async move {
                        if request.uri().path() == PATH && stalled.load(Ordering::Acquire) {
                            entered.notify_one();
                            std::future::pending::<()>().await;
                        }
                        next.run(request).await
                    }
                },
            ))
        })
        .await;
        let (sender, _) = configure(&replicas[0]).await;
        let (receiver, lanes) = configure(&replicas[1]).await;
        let target = &replicas[1].coordinator.instance_id;
        let bucket = receiver.fixture_view().unwrap().my_assigned_buckets()[0];
        sender.committed_bucket(bucket, WorkKind::Sandbox);
        timeout(Duration::from_secs(1), lanes[0].notified())
            .await
            .unwrap();
        let first_until = wait_for_attempt(&sender, target, bucket).await;
        for _ in 0..16 {
            sender.committed_bucket(bucket, WorkKind::Sandbox);
        }
        assert_eq!(
            sender.fixture_poke_state(target, bucket),
            (false, Some(first_until))
        );
        tokio::time::sleep_until(first_until).await;

        let outbound = sender.hold_fixture_outbound().await;
        stalled.store(true, Ordering::Release);
        for _ in 0..16 {
            sender.committed_bucket(bucket, WorkKind::Sandbox);
        }
        assert_eq!(sender.fixture_poke_state(target, bucket), (true, None));
        assert!(timeout(Duration::from_millis(70), entered.notified())
            .await
            .is_err());
        assert_eq!(sender.fixture_poke_state(target, bucket), (true, None));
        let send_started = Instant::now();
        drop(outbound);
        timeout(Duration::from_millis(100), entered.notified())
            .await
            .unwrap();
        let next_until = wait_for_attempt(&sender, target, bucket).await;
        let measured = next_until - Duration::from_millis(100);
        assert!(measured.duration_since(send_started) >= Duration::from_millis(50));
        assert!(measured.duration_since(send_started) < Duration::from_millis(150));
        assert!(lanes[0].notified().now_or_never().is_none());
    }

    #[tokio::test]
    async fn warm_pool_pokes_coalesce_trailing_edge_instead_of_dropping_inside_repeat_window() {
        let (_, replicas) = cluster(2).await;
        let (sender, _) = configure(&replicas[0]).await;
        let (receiver, _) = configure(&replicas[1]).await;
        let bucket = receiver.fixture_view().unwrap().my_assigned_buckets()[0];
        let warm_pool_lane = receiver.lane_notify(WorkKind::WarmPool);

        sender.committed_bucket(bucket, WorkKind::WarmPool);
        timeout(Duration::from_secs(1), warm_pool_lane.notified())
            .await
            .unwrap();
        let first_delivered = Instant::now();
        tokio::time::sleep(Duration::from_millis(15)).await;

        // Burst of trailing detaches inside the 100ms repeat window must not be dropped.
        for _ in 0..8 {
            sender.committed_bucket(bucket, WorkKind::WarmPool);
        }
        assert!(warm_pool_lane.notified().now_or_never().is_none());
        timeout(Duration::from_millis(400), warm_pool_lane.notified())
            .await
            .expect("trailing warm pool wake must arrive after repeat window");
        assert!(first_delivered.elapsed() >= Duration::from_millis(80));
    }

    #[tokio::test]
    async fn command_poke_does_not_rate_limit_sandbox_poke_for_the_same_bucket() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let hits = Arc::new(AtomicUsize::new(0));
        let (_, replicas) = cluster_with_middleware(2, Default::default(), |router| {
            let hits = hits.clone();
            router.layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let hits = hits.clone();
                    async move {
                        if request.uri().path() == PATH {
                            hits.fetch_add(1, Ordering::SeqCst);
                        }
                        next.run(request).await
                    }
                },
            ))
        })
        .await;
        let (sender, _) = configure(&replicas[0]).await;
        let (receiver, lanes) = configure(&replicas[1]).await;
        let command_admitted = Arc::new(Notify::new());
        receiver.attach_command_admitted(command_admitted.clone());
        let target = &replicas[1].coordinator.instance_id;
        let view = receiver.fixture_view().unwrap();
        let sandbox = (0..10_000)
            .map(|index| layer2_core::SandboxId(format!("sbx-poke-kind-{index}")))
            .find(|id| {
                view.owner_of(layer2_core::sandbox_shard_id(id.as_str()))
                    .is_some_and(|owner| owner.instance_id == *target)
            })
            .expect("sandbox assigned to receiver");
        let bucket = layer2_core::sandbox_shard_id(sandbox.as_str());

        sender.command_committed(&sandbox);
        timeout(Duration::from_secs(1), command_admitted.notified())
            .await
            .unwrap();
        timeout(Duration::from_secs(1), lanes[0].notified())
            .await
            .unwrap();
        let first_until = wait_for_attempt(&sender, target, bucket).await;
        assert!(first_until > Instant::now());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        sender.committed(&sandbox, WorkKind::Sandbox);
        timeout(Duration::from_secs(1), lanes[0].notified())
            .await
            .expect("sandbox admission poke must not be rate-limited by command poke");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    async fn send_hint(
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
                &Uri::from_static(PATH),
                HeaderMap::new(),
                &body,
            )
            .unwrap();
        client()
            .post(format!("{}{PATH}", receiver.address))
            .headers(headers)
            .body(body)
            .send()
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn moved_bucket_and_expired_sender_cannot_wake_the_receiver() {
        let (_, replicas) = cluster(3).await;
        let (receiver, lanes, router) = configure_router(&replicas[1]).await;
        let before = receiver.fixture_view().unwrap();
        replicas[0].coordinator.begin_drain().await;
        replicas[1].coordinator.maintain().await.unwrap();
        let updates = replicas[1].coordinator.subscribe_membership();
        router
            .replace_membership(&updates.borrow(), Instant::now())
            .unwrap();
        let after = receiver.fixture_view().unwrap();
        let moved = before
            .my_assigned_buckets()
            .iter()
            .copied()
            .find(|bucket| {
                after.owner_of(*bucket).unwrap().instance_id != replicas[1].coordinator.instance_id
            })
            .expect("at least one bucket moves when the lowest-ranked member leaves");
        let token = recipient(before.owner_of(moved).unwrap());
        assert_eq!(
            send_hint(&replicas[2], &replicas[1], &token, moved).await,
            StatusCode::CONFLICT
        );
        assert!(lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(10)).await;
        replicas[1].coordinator.maintain().await.unwrap();
        tokio::time::advance(Duration::from_secs(6)).await;
        replicas[1].coordinator.maintain().await.unwrap();
        router
            .replace_membership(&updates.borrow(), Instant::now())
            .unwrap();
        tokio::time::resume();
        let current = receiver.fixture_view().unwrap();
        let bucket = current.my_assigned_buckets()[0];
        let token = recipient(current.owner_of(bucket).unwrap());
        assert_eq!(
            send_hint(&replicas[2], &replicas[1], &token, bucket).await,
            StatusCode::FORBIDDEN
        );
        assert!(lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));
    }

    #[tokio::test]
    async fn a_committed_consumption_reaches_its_lane_owner_as_itself() {
        use crate::store::native_prepared::{
            PreparedCommit, PreparedConsumption, PreparedConsumptionSink,
        };
        use layer2_core::warm_pool::WarmPoolLane;

        let (_, replicas) = cluster(2).await;
        let (first, _) = configure(&replicas[0]).await;
        let (second, _) = configure(&replicas[1]).await;
        let bucket = WarmPoolLane::Agent.shard_id();
        let view = first.fixture_view().unwrap();
        let owner = &view.owner_of(bucket).unwrap().instance_id;
        let (sender, receiver, sender_id) = if *owner == replicas[1].coordinator.instance_id {
            (&first, &second, &replicas[0].coordinator.instance_id)
        } else {
            (&second, &first, &replicas[1].coordinator.instance_id)
        };
        let woken = receiver.lane_notify(WorkKind::PreparedBuffer);
        let consumption = PreparedConsumption {
            operation_id: "op-1".into(),
            reservation_id: "rsv-1".into(),
            sandbox_id: "rsv-1".into(),
            lane: WarmPoolLane::Agent,
            commit: PreparedCommit::Confirmed,
        };
        PreparedConsumptionSink::committed(sender, consumption.clone());
        timeout(Duration::from_secs(1), woken.notified())
            .await
            .unwrap();

        // The owner holds the receipt itself, marked as having crossed processes.
        let pickup = receiver.prepared_pickup(&[bucket]);
        assert_eq!(pickup.consumptions.len(), 1);
        let receipt = &pickup.consumptions[0];
        assert_eq!(receipt.consumption, consumption);
        assert_eq!(
            receipt.origin.relayed_by.as_deref(),
            Some(sender_id.as_str())
        );
        assert_eq!(receipt.origin.committed_mono_ns, None);
        assert!(!receipt.wake_id.is_empty());
    }
}
