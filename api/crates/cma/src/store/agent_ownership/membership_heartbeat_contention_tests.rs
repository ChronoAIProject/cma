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
}
