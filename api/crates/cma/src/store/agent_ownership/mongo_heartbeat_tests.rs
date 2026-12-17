//! A transient member heartbeat failure against real Mongo skips one tick. It
//! extends no lease, and a peer still waits for durable owner expiry.
use super::*;
use layer2_core::agent_ownership::{Authority, OwnershipCoordinator, HEARTBEAT_INTERVAL_MS};
use mongodb::options::ClientOptions;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

#[test]
fn membership_timing_matches_proven_defaults() {
    assert_eq!(
        (
            MEMBER_LEASE_MS,
            HEARTBEAT_INTERVAL_MS,
            layer2_core::agent_ownership::STORE_DEADLINE_MS
        ),
        (15_000, 3_000, 2_000)
    );
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn membership_registration_and_renewal_leave_fifteen_seconds_on_store_clock() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("use disposable Mongo");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_member_timing_{}", uuid::Uuid::new_v4().simple());
    let store = MongoAgentOwnership::open(&client, &name).await.unwrap();
    let id = "timing-member";
    let fast_peer = "fast-profile-peer";
    store.register(member(fast_peer)).await.unwrap();
    let fast_expiry = store.server_now().await.unwrap() + 3_600;
    store
        .members
        .update_one(
            doc! {"_id": fast_peer},
            doc! {"$set": {"expires_at": mongodb::bson::DateTime::from_millis(fast_expiry)}},
        )
        .await
        .unwrap();
    let mut remaining = Vec::new();
    for registration in [true, false] {
        let before = store.server_now().await.unwrap();
        let membership = if registration {
            store.register(member(id)).await.unwrap()
        } else {
            store
                .heartbeat_until(id, Instant::now() + Duration::from_secs(2))
                .await
                .unwrap()
        };
        let after = store.server_now().await.unwrap();
        let row = membership
            .members
            .iter()
            .find(|row| row.instance_id == id)
            .unwrap();
        let peer = membership
            .members
            .iter()
            .find(|row| row.instance_id == fast_peer)
            .unwrap();
        assert_eq!(peer.expires_at_ms, fast_expiry);
        remaining.push((row.expires_at_ms - after, row.expires_at_ms - before));
    }
    store.database.drop().await.unwrap();
    for (lower, upper) in remaining {
        assert!(
            (14_500..=15_000).contains(&lower) && (15_000..=15_500).contains(&upper),
            "membership lifetime bracket: {lower}..={upper} ms"
        );
    }
}

// Only the faulted member's maintenance heartbeat uses the tagged client. Its
// renewals, effects, cleanup drain and the peer's whole membership use an
// unaffected connection pool.
struct HeartbeatRouted {
    inner: Arc<MongoAgentOwnership>,
    heartbeat: MongoAgentOwnership,
}

#[async_trait::async_trait]
impl OwnershipStore for HeartbeatRouted {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        // After an injected shutdown error the tagged client can stay busy
        // past the 2 s bound, so cleanup would otherwise wait for it.
        if draining {
            return self.inner.heartbeat(id, draining).await;
        }
        self.heartbeat.heartbeat(id, draining).await
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.heartbeat.heartbeat_until(id, until).await
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.inner.membership().await
    }
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.owner(id).await
    }
    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.inner.has_owner_history(id).await
    }
    async fn acquire(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.acquire(id, instance).await
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.inner.renew(token).await
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

struct Fixture {
    store: Arc<MongoAgentOwnership>,
    app: String,
    faulted: Arc<OwnershipCoordinator>,
    peer: Arc<OwnershipCoordinator>,
    id: AgentId,
    owner: Arc<Authority>,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("use disposable Mongo");
        let client = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("cma_heartbeat_skip_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap());
        store
            .database
            .create_collection("test_controls")
            .await
            .unwrap();
        let app = format!("heartbeat-skip-{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let tagged = Client::with_options(options).unwrap();
        let routed = Arc::new(HeartbeatRouted {
            inner: store.clone(),
            heartbeat: MongoAgentOwnership::open(&tagged, &name).await.unwrap(),
        });
        let faulted = OwnershipCoordinator::register(routed, member("heartbeat-faulted"))
            .await
            .unwrap();
        let peer = OwnershipCoordinator::register(store.clone(), member("heartbeat-peer"))
            .await
            .unwrap();
        let mut owned = None;
        for index in 0..128 {
            let id = AgentId(format!("heartbeat-agent-{index}"));
            if preferred(&store, &id).await == faulted.instance_id {
                seed_fixture_agent(&store, &id).await;
                let owner = faulted.acquire(&id).await.unwrap().unwrap();
                owned = Some((id, owner));
                break;
            }
        }
        let (id, owner) = owned.expect("fixture contains an Agent preferred by the faulted member");
        Self {
            store,
            app,
            faulted,
            peer,
            id,
            owner,
        }
    }

    async fn arm(&self, mode: mongodb::bson::Bson, fault: Document) {
        let mut data = doc! {"failCommands": ["findAndModify"], "appName": &self.app};
        data.extend(fault);
        self.store
            .client
            .database("admin")
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": mode, "data": data})
            .await
            .unwrap();
    }

    async fn disarm(&self) {
        self.store
            .client
            .database("admin")
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .expect("disable injected fault before assertions");
    }

    async fn lease(&self) -> Option<OwnershipLease> {
        self.store.owner(&self.id).await.unwrap()
    }

    // A real fenced effect requires the live member row and exact owner token.
    async fn effect(&self, key: &str) -> Result<(), String> {
        let effect = async {
            let mut session = self.store.client.start_session().await.unwrap();
            start_transaction(&mut session).await.unwrap();
            self.store
                .fence_transaction(&self.owner.token, &mut session)
                .await
                .map_err(|error| format!("fence refused: {error:?}"))?;
            self.store
                .database
                .collection::<Document>("test_controls")
                .insert_one(doc! {"_id": key})
                .session(&mut session)
                .await
                .unwrap();
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(()),
                _ => Err("effect commit was not confirmed".into()),
            }
        };
        self.owner
            .run(effect)
            .await
            .map_err(|_| "authority is not current".to_string())?
    }

    async fn close(&self) {
        self.disarm().await;
        self.faulted.begin_drain().await;
        self.peer.begin_drain().await;
        self.store.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo replica set"]
async fn slow_member_heartbeat_skips_one_tick_without_renewing_or_yielding_the_agent() {
    let fixture = Fixture::new().await;
    let original = fixture.lease().await.unwrap();
    fixture
        .arm(
            doc! {"times": 1_i32}.into(),
            doc! {"blockConnection": true, "blockTimeMS": 2_500_i32},
        )
        .await;
    let started = Instant::now();
    let skipped = fixture.faulted.maintain().await;
    let elapsed = started.elapsed();
    let during_skip = fixture.lease().await;
    let peer_claim = fixture.peer.acquire(&fixture.id).await;
    let effect = fixture.effect("during-skipped-tick").await;
    let ready = fixture.faulted.is_ready();
    let failed = *fixture.faulted.failure_signal().borrow();
    let current = fixture.owner.is_current();
    // The next scheduled tick is already due after the bounded heartbeat.
    fixture.disarm().await;
    let recovered = fixture.faulted.maintain().await;
    let renewed = fixture.lease().await;
    eprintln!(
        "heartbeat_skip elapsed_ms={} skipped={:?} ready={ready} failed={failed} current={current} effect={effect:?}",
        elapsed.as_millis(),
        skipped.as_ref().map(Vec::len),
    );
    fixture.close().await;

    assert!(skipped.unwrap().is_empty());
    assert!(elapsed >= Duration::from_millis(1_900));
    assert!(elapsed < Duration::from_secs(3), "heartbeat budget widened");
    assert!(ready && !failed && current);
    assert_eq!(during_skip, Some(original.clone()), "skipped tick renewed");
    assert!(peer_claim.unwrap().is_none(), "peer claimed a live owner");
    effect.unwrap();
    recovered.unwrap();
    let renewed = renewed.unwrap();
    assert_eq!(renewed.token, original.token);
    assert!(renewed.expires_at_ms > original.expires_at_ms);
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo replica set"]
async fn failing_member_heartbeats_end_at_membership_expiry_before_any_takeover() {
    let fixture = Fixture::new().await;
    // Measure the confirmed member cutoff independently of the longer owner lease.
    let started = Instant::now();
    fixture.faulted.maintain().await.unwrap();
    let membership = fixture.faulted.subscribe_membership();
    let layer2_core::agent_ownership::MembershipUpdate::Confirmed(view) =
        membership.borrow().clone()
    else {
        panic!("expected a confirmed membership before the outage");
    };
    let member_until = view.valid_until;
    let original = fixture.lease().await.unwrap();
    fixture
        .arm("alwaysOn".into(), doc! {"errorCode": 91_i32})
        .await;
    let tick = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    let mut scheduled = tick;
    let mut skipped = 0;
    let mut failed_tick = None;
    let mut observations = Vec::new();
    // The successor, when it took over, and the next tick still to run.
    let mut takeover = None;
    while (takeover.is_none() || failed_tick.is_none())
        && started.elapsed() < Duration::from_secs(40)
    {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if started.elapsed() >= scheduled {
            fixture.peer.maintain().await.unwrap();
            if failed_tick.is_some() {
                assert!(fixture.faulted.maintain().await.is_err());
            } else {
                match fixture.faulted.maintain().await {
                    Ok(handoffs) => {
                        assert!(handoffs.is_empty());
                        assert!(Instant::now() < member_until);
                        assert_eq!(fixture.lease().await, Some(original.clone()));
                        skipped += 1;
                    }
                    Err(_) => {
                        assert!(fixture.faulted.membership_expired());
                        failed_tick = Some(started.elapsed());
                    }
                }
            }
            scheduled += tick;
        }
        if takeover.is_some() {
            continue;
        }
        // The durable lease may expire unrenewed; local authority must end first.
        match fixture.lease().await {
            Some(lease) if lease.token != original.token => {
                observations.push("durable owner changed before takeover");
            }
            None if fixture.owner.is_current() => {
                observations.push("local authority outlived its durable lease");
            }
            _ => (),
        }
        if let Some(next) = fixture.peer.acquire(&fixture.id).await.unwrap() {
            // Neither the production failure watcher nor the next tick may
            // have run yet, but the faulted member must have stopped acting.
            if fixture.owner.is_current() || fixture.faulted.is_ready() {
                observations.push("successor overlapped the faulted owner");
            }
            if fixture.effect("at-takeover").await != Err("authority is not current".into()) {
                observations.push("faulted owner was not refused at takeover");
            }
            assert!(fixture.store.server_now().await.unwrap() >= original.expires_at_ms);
            takeover = Some((next, started.elapsed()));
        }
    }
    let old_check = fixture.store.check(&original.token).await;
    let late = fixture.effect("after-takeover").await;
    eprintln!(
        "heartbeat_outage skipped={skipped} failed_tick_ms={:?} takeover_ms={:?} observations={observations:?}",
        failed_tick.map(|at| at.as_millis()),
        takeover.as_ref().map(|(_, at)| at.as_millis()),
    );
    fixture.close().await;

    assert!(observations.is_empty(), "{observations:?}");
    let (successor, takeover_at) = takeover.expect("a healthy peer claims the Agent after expiry");
    assert_eq!(successor.token.epoch, original.token.epoch + 1);
    let failed_tick = failed_tick.expect("membership expiry stays process-fatal");
    assert!(skipped > 0, "expected a skipped heartbeat before expiry");
    assert!(started + failed_tick >= member_until);
    assert!(started + failed_tick <= member_until + tick);
    assert!(failed_tick <= takeover_at);
    assert_eq!(old_check, Err(OwnershipError::Stale));
    assert!(late.is_err(), "late effect used the expired owner");
}
