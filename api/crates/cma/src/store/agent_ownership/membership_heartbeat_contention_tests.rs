use super::*;
use crate::store::agent_ownership::admission::MemberPermit;
use crate::store::transaction_terminal::GuardedTerminal as _;

impl Fixture {
    async fn wait_for_fault(&self, previous: i64) {
        self.admin
            .database("admin")
            .run_command(doc! {
                "waitForFailPoint": "failCommand", "timesEntered": previous + 1, "maxTimeMS": 2_000,
            })
            .await
            .unwrap();
    }

    async fn occupy_business_pool(&self, commands: &[&str]) -> tokio::task::JoinHandle<()> {
        let count = self
            .fault_commands(
                commands,
                doc! {"blockConnection": true, "blockTimeMS": 2_000_i32},
            )
            .await;
        let members = self.store.members.clone();
        let busy = tokio::spawn(async move {
            members.find_one(doc! {}).await.unwrap();
        });
        self.wait_for_fault(count).await;
        busy
    }

    async fn lock_member(&self) -> (MemberPermit, ClientSession) {
        let permit = self
            .store
            .admit_member_write(
                MEMBER,
                Instant::now() + Duration::from_secs(2),
                "publish_connection",
            )
            .await
            .unwrap()
            .unwrap();
        let mut session = self.store.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let written = self
            .store
            .members
            .update_one(
                doc! {"_id": MEMBER},
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(written.modified_count, 1);
        self.take_commands();
        (permit, session)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn delayed_majority_read_leaves_a_fresh_confirmation_inside_the_prior_lease() {
    let fixture = Fixture::new().await;
    let events = HeartbeatEvents::default();
    let _guard = events.capture();
    fixture
        .fault(
            "find",
            doc! {"blockConnection": true, "blockTimeMS": 1300_i32},
        )
        .await;
    let started = Instant::now();
    let until = started + Duration::from_millis(2000);
    let late = fixture.store.heartbeat_sample_until(MEMBER, until).await;
    let next = fixture.store.heartbeat_sample_until(MEMBER, until).await;
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert_eq!(late, Err(HeartbeatError::Deadline));
    let (sampled, view) = next.unwrap();
    assert!(sampled >= started + Duration::from_millis(1000));
    assert!(view
        .members
        .iter()
        .any(|member| member.instance_id == MEMBER && member.is_live(view.now_ms)));
    assert_eq!(commands.iter().filter(|(name, _)| name == WRITE).count(), 2);
    assert_eq!(
        commands.iter().filter(|(name, _)| name == "find").count(),
        2
    );
    assert!(commands.iter().all(|(name, _)| name != "killSessions"));
    events.check(&[r#"phase="membership_read" outcome="deadline""#]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn heartbeat_confirms_while_the_business_connection_pool_is_full() {
    let fixture = Fixture::with_pool_size(Some(1)).await;
    let busy = fixture.occupy_business_pool(&["find"]).await;
    let view = fixture.heartbeat(800).await;
    let still_busy = !busy.is_finished();
    busy.await.unwrap();
    fixture.finish().await;

    assert!(still_busy);
    let view = view.unwrap();
    assert!(view.members.iter().any(|member| {
        member.instance_id == MEMBER && !member.draining && member.is_live(view.now_ms)
    }));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelled_heartbeat_cleans_up_and_retries_before_business_connections_return() {
    let fixture = Fixture::with_pool_size(Some(1)).await;
    let busy = fixture.occupy_business_pool(&["find", WRITE]).await;
    fixture.take_commands();
    let first = fixture.heartbeat(450).await;
    let next = fixture.heartbeat(800).await;
    let commands = fixture.take_commands();
    let still_busy = !busy.is_finished();
    busy.await.unwrap();
    fixture.finish().await;

    assert_eq!(first, Err(HeartbeatError::Deadline));
    assert!(still_busy);
    assert!(next.is_ok(), "{next:?}");
    let observed: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(observed, [WRITE, "killSessions", WRITE, "find"]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn heartbeat_respects_the_member_write_lock_and_recovers_after_abort() {
    let fixture = Fixture::new().await;
    let (busy, mut session) = fixture.lock_member().await;
    let blocked = join_cleanup(fixture.heartbeat(800)).await;
    let commands = fixture.take_commands();
    session.abort_guarded().await.unwrap();
    drop(busy);
    let recovered = fixture.heartbeat(1200).await;
    fixture.finish().await;

    assert_eq!(blocked, Err(HeartbeatError::Deadline));
    let writes: Vec<_> = commands.iter().filter(|(name, _)| name == WRITE).collect();
    assert_eq!(writes.len(), 1, "the heartbeat must reach the locked row");
    assert!(matches!(writes[0].1.get_i64("maxTimeMS"), Ok(1..=550)));
    assert!(commands.iter().all(|(name, _)| name != "find"));
    let view = recovered.unwrap();
    assert!(view.members.iter().any(|member| {
        member.instance_id == MEMBER && !member.draining && member.is_live(view.now_ms)
    }));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn a_delayed_heartbeat_cannot_undo_a_concurrent_drain() {
    let fixture = Fixture::new().await;
    let previous = fixture
        .fault(
            WRITE,
            doc! {
                "blockConnection": true, "blockTimeMS": 1000_i32,
            },
        )
        .await;
    let (heartbeat, drained) = tokio::join!(fixture.heartbeat(2000), async {
        fixture.wait_for_fault(previous).await;
        fixture.store.heartbeat(MEMBER, true).await
    });
    let row = fixture
        .store
        .members
        .find_one(doc! {"_id": MEMBER})
        .await
        .unwrap()
        .unwrap();
    fixture.finish().await;

    drained.unwrap();
    assert_eq!(heartbeat, Err(HeartbeatError::Store(OwnershipError::Stale)));
    assert!(row.get_bool("draining").unwrap());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn delayed_heartbeat_cleanup_cannot_reopen_an_expired_member() {
    let fixture = Fixture::new().await;
    let events = HeartbeatEvents::default();
    let _guard = events.capture();
    let (busy, mut session) = fixture.lock_member().await;
    // Keep the first write blocked until its server deadline. A cancelled
    // client must retain the heartbeat permit until the session is settled.
    let previous = fixture
        .fault(
            "killSessions",
            doc! {
                "blockConnection": true, "blockTimeMS": (MEMBER_LEASE_MS + 500) as i32,
            },
        )
        .await;
    let second = join_cleanup(async {
        tokio::time::timeout(Duration::from_millis(450), fixture.heartbeat(1800))
            .await
            .expect_err("the business transaction must still hold the write lock");
        fixture.wait_for_fault(previous).await;
        fixture.heartbeat(550).await
    })
    .await;
    let commands = fixture.take_commands();
    session.abort_guarded().await.unwrap();
    drop(busy);
    let expired = fixture.store.member_expiry_confirmed(MEMBER).await.unwrap();
    let late = fixture.heartbeat(1200).await;
    fixture.finish().await;

    assert_eq!(second, Err(HeartbeatError::Deadline));
    let writes: Vec<_> = commands.iter().filter(|(name, _)| name == WRITE).collect();
    assert_eq!(writes.len(), 1, "cleanup must fence the second heartbeat");
    let kills: Vec<_> = commands
        .iter()
        .filter(|(name, _)| name == "killSessions")
        .collect();
    assert_eq!(kills.len(), 1);
    assert_eq!(
        kills[0].1.get_array("killSessions").unwrap(),
        &[Bson::Document(
            writes[0].1.get_document("lsid").unwrap().clone()
        )]
    );
    assert!(expired);
    assert_eq!(late, Err(HeartbeatError::Store(OwnershipError::Stale)));
    events.check(&[
        r#"phase="write" outcome="caller_cancelled""#,
        r#"phase="member_admission" outcome="deadline""#,
        r#"phase="validate_expiry" outcome="stale""#,
    ]);
}
