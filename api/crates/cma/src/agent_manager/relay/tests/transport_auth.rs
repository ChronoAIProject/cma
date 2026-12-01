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

#[tokio::test]
async fn audited_settings_keep_typed_overload_on_either_hop_and_recover() {
    let (store, replicas) = cluster_fixture::audited_cluster(2, Default::default()).await;
    let id = AgentId("agt-audited-settings".into());
    let (owner, _authority) = acquire(&store, &replicas, &id).await;
    let peer = (owner + 1) % replicas.len();
    for replica in &replicas {
        replica.relay.enable_settings_owner_routing();
    }
    let client = client();
    let patch = |replica: usize| {
        client
            .patch(format!(
                "{}/api/v1/agents/{id}/settings",
                replicas[replica].address
            ))
            .bearer_auth("synthetic-authorized")
            .header("content-type", "application/json")
            .body("{}")
    };
    let budget = replicas[owner].relay.hold_fixture_ordinary_body_budget();
    for ingress in [owner, peer] {
        let refusal = patch(ingress).send().await.unwrap();
        assert_eq!(refusal.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(refusal.headers()["retry-after"], "1");
        assert_eq!(
            refusal.headers()["content-type"],
            "application/problem+json"
        );
        assert_eq!(
            refusal.json::<serde_json::Value>().await.unwrap()["code"],
            "relay_capacity_exhausted"
        );
    }
    drop(budget);
    let response = patch(peer).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["instance"], replicas[owner].coordinator.instance_id);
    assert_eq!(body["bytes"], 2);
}

#[tokio::test]
async fn audited_ordinary_bytes_stay_charged_until_drop_or_relay_admission() {
    let (_, replicas) = cluster(2).await;
    let owner = &replicas[0];
    let sender = &replicas[1];
    let relay = &owner.relay;
    let id = AgentId("agt-audit-buffer".into());
    let uri: Uri = format!("/api/v1/agents/{id}/settings").parse().unwrap();
    let token = OwnershipToken {
        agent_id: id,
        instance_id: owner.coordinator.instance_id.clone(),
        epoch: 1,
        protocol: PROTOCOL_VERSION,
    };
    let bytes = b"{\"fixture\":true}";
    let baseline = relay.fixture_body_capacity();
    let charged = [baseline[0] - bytes.len(), baseline[1], baseline[2]];
    for admit in [false, true] {
        let headers = sender
            .relay
            .authentication
            .signed_headers(
                &sender.coordinator.instance_id,
                &token,
                &Method::PATCH,
                &uri,
                HeaderMap::new(),
                bytes,
            )
            .unwrap();
        let mut request = axum::http::Request::builder()
            .method(Method::PATCH)
            .uri(&uri)
            .body(axum::body::Body::from(bytes.as_slice()))
            .unwrap();
        *request.headers_mut() = headers;
        let (mut buffered, signed) = relay.classify_audit_hop(request).await.unwrap();
        assert!(signed);
        assert_eq!(relay.fixture_body_capacity(), charged);
        if admit {
            let permit =
                ingress::take_body_budget(relay, &mut buffered, http::body_limit(uri.path()))
                    .unwrap();
            assert_eq!(permit.num_permits(), bytes.len());
            assert_eq!(relay.fixture_body_capacity(), charged);
            drop(buffered);
            assert_eq!(relay.fixture_body_capacity(), charged);
            drop(permit);
        } else {
            drop(buffered);
        }
        assert_eq!(relay.fixture_body_capacity(), baseline);
    }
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
        let (wake, lanes, _) = configure_router(instance, None).await;
        (wake, lanes)
    }

    async fn configure_router(
        instance: &Instance,
        creation: Option<Arc<Notify>>,
    ) -> (WakeAfterCommit, Lanes, Arc<ShardRouter>) {
        let coordinator = instance.coordinator.clone();
        coordinator.maintain().await.unwrap();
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
                (lanes.clone(), creation),
            )
            .unwrap();
        (wake, lanes, router)
    }

    #[tokio::test]
    async fn signed_poke_wakes_remote_lanes() {
        let (_, replicas) = cluster(2).await;
        let (sender, sender_lanes) = configure(&replicas[0]).await;
        let creation = Arc::new(Notify::new());
        let (receiver, receiver_lanes, _) =
            configure_router(&replicas[1], Some(creation.clone())).await;
        let target = receiver.fixture_view().unwrap();
        let bucket = target.my_assigned_buckets()[0];
        let owner = target.owner_of(bucket).unwrap();

        receiver.committed_bucket(bucket, WorkKind::Agent);
        assert!(receiver_lanes[WorkKind::Agent as usize]
            .notified()
            .now_or_never()
            .is_some());
        assert!(creation.notified().now_or_never().is_some());
        receiver.committed_bucket(bucket, WorkKind::Workspace);
        assert!(receiver_lanes[WorkKind::Workspace as usize]
            .notified()
            .now_or_never()
            .is_some());
        assert!(creation.notified().now_or_never().is_none());

        let receiver_lanes = receiver_lanes.iter().chain(std::iter::once(&creation));
        sender.committed_bucket(bucket, WorkKind::Agent);
        for lane in receiver_lanes.clone() {
            timeout(Duration::from_secs(1), lane.notified())
                .await
                .unwrap();
        }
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
                .clone()
                .all(|lane| lane.notified().now_or_never().is_none()));
        }
        let (request, payload) = probe(&body, recipient(owner));
        let request = request.body(payload);
        let replay = request.try_clone().unwrap();
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        for lane in receiver_lanes.clone() {
            assert!(lane.notified().now_or_never().is_some());
            assert!(lane.notified().now_or_never().is_none());
        }
        assert_eq!(replay.send().await.unwrap().status(), StatusCode::FORBIDDEN);
        for lane in receiver_lanes {
            assert!(lane.notified().now_or_never().is_none());
        }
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
        let (receiver, lanes, router) = configure_router(&replicas[1], None).await;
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
}
