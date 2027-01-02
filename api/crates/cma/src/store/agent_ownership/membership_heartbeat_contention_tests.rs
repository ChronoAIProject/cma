use super::*;
use crate::store::agent_ownership::admission::MemberPermit;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::agent_ownership::{HEARTBEAT_INTERVAL_MS, STORE_DEADLINE_MS};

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
async fn majority_read_can_prove_a_heartbeat_after_write_concern_times_out() {
    let short_budget = STORE_DEADLINE_MS / 2;
    for (budget_ms, maximum_ms) in [
        (short_budget, short_budget),
        (
            HEARTBEAT_INTERVAL_MS + STORE_DEADLINE_MS,
            HEARTBEAT_INTERVAL_MS,
        ),
    ] {
        let fixture = Fixture::new().await;
        fixture
            .fault(
                WRITE,
                doc! {"writeConcernError": {"code": 50_i32, "errmsg": "synthetic write concern"}},
            )
            .await;
        let outcome = join_cleanup(fixture.heartbeat(budget_ms)).await;
        let commands = fixture.take_commands();
        fixture.finish().await;

        let view = outcome.unwrap();
        assert!(view.members.iter().any(|member| {
            member.instance_id == MEMBER && !member.draining && member.is_live(view.now_ms)
        }));
        let observed: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(observed, [WRITE, "find"]);
        let write = &commands[0].1;
        assert!(write.get_bool("new").unwrap());
        let read = &commands[1].1;
        let concern = read.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "majority");
        assert!(concern.get_timestamp("afterClusterTime").is_ok());
        assert_eq!(
            read.get_document("lsid").unwrap(),
            write.get_document("lsid").unwrap()
        );
        let maximum_ms = i32::try_from(maximum_ms).unwrap();
        assert!(matches!(read.get_i32("maxTimeMS"), Ok(ms) if (1..=maximum_ms).contains(&ms)));
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn a_settled_heartbeat_finishes_readback_without_rewriting_the_member() {
    let fixture = Fixture::new().await;
    fixture
        .fault(
            "find",
            doc! {"blockConnection": true, "blockTimeMS": 850_i32},
        )
        .await;
    let started = Instant::now();
    let write_until = started + Duration::from_millis(750);
    let read_until = started + Duration::from_millis(1500);
    let result = fixture
        .store
        .heartbeat_with_readback(MEMBER, write_until, read_until)
        .await;
    let elapsed = started.elapsed();
    let commands = fixture.take_commands();
    fixture.finish().await;
    let (sample, view) = result.unwrap();
    assert!(sample < write_until);
    assert!(elapsed >= Duration::from_millis(800));
    assert!(view
        .members
        .iter()
        .any(|m| m.instance_id == MEMBER && m.is_live(view.now_ms)));
    let observed: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(observed, [WRITE, "find"]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn a_settled_heartbeat_cannot_read_beyond_the_confirmed_deadline() {
    let fixture = Fixture::new().await;
    fixture
        .fault(
            "find",
            doc! {"blockConnection": true, "blockTimeMS": 900_i32},
        )
        .await;
    let started = Instant::now();
    let write_until = started + Duration::from_millis(450);
    let read_until = started + Duration::from_millis(650);
    let result = fixture
        .store
        .heartbeat_with_readback(MEMBER, write_until, read_until)
        .await;
    let elapsed = started.elapsed();
    let commands = fixture.take_commands();
    fixture.finish().await;
    assert_eq!(result, Err(HeartbeatError::Deadline));
    assert!(elapsed >= Duration::from_millis(650));
    assert!(elapsed < Duration::from_millis(900));
    let observed: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(observed, [WRITE, "find"]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelled_causal_read_does_not_hold_the_next_heartbeat_writer() {
    use std::future::{poll_fn, Future};
    use std::task::Poll;

    let fixture = Fixture::new().await;
    fixture
        .fault(
            WRITE,
            doc! {"writeConcernError": {"code": 50_i32, "errmsg": "synthetic write concern"}},
        )
        .await;
    let available = join_cleanup(async {
        let mut pending = Box::pin(fixture.heartbeat(1500));
        poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            if fixture
                .commands
                .lock()
                .unwrap()
                .iter()
                .any(|(name, _)| name == "find")
            {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        // Reproduce a deadline after receipt of the write but before the
        // causal read returns. No cleanup task can run until this task yields.
        drop(pending);
        let next = fixture.store.admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(1),
            "heartbeat",
        );
        tokio::pin!(next);
        matches!(futures_util::poll!(&mut next), Poll::Ready(Ok(Some(_))))
    })
    .await;
    let commands = fixture.take_commands();
    fixture.finish().await;
    assert!(
        available,
        "a read-only confirmation must not occupy the writer"
    );
    let names: Vec<_> = commands.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, [WRITE, "find"]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn slow_member_write_finishes_in_one_attempt_before_the_confirmed_lease_expires() {
    use layer2_core::agent_ownership::{MaintenancePolicy, MaintenanceStep, OwnershipCoordinator};

    let fixture = Fixture::new().await;
    let mut store = fixture.store.clone();
    let mut member = store.membership().await.unwrap().members.remove(0);
    member.instance_id = "delayed-member".into();
    store.admission = Some(Arc::new(MemberAdmission::new(member.instance_id.clone())));
    let coordinator = OwnershipCoordinator::register_with_policy(
        Arc::new(store),
        member,
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let MaintenanceStep::Confirmed { next_at, .. } = coordinator.maintain_step().await.unwrap()
    else {
        panic!("the initial heartbeat must confirm membership");
    };
    fixture.take_commands();
    fixture
        .fault(
            WRITE,
            doc! {"blockConnection": true, "blockTimeMS": 1_650_i32},
        )
        .await;
    tokio::time::sleep_until(next_at).await;
    let started = Instant::now();
    let result = coordinator.maintain_step().await;
    let elapsed = started.elapsed();
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert!(elapsed >= Duration::from_millis(1_600));
    assert!(matches!(result, Ok(MaintenanceStep::Confirmed { .. })));
    assert!(coordinator.is_ready());
    assert_eq!(commands.iter().filter(|(name, _)| name == WRITE).count(), 1);
    assert!(commands.iter().all(|(name, _)| name != "killSessions"));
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
    let first_until = started + Duration::from_millis(STORE_DEADLINE_MS / 2);
    let until = started + Duration::from_millis(STORE_DEADLINE_MS);
    let late = fixture
        .store
        .heartbeat_sample_until(MEMBER, first_until)
        .await;
    let next = fixture.store.heartbeat_sample_until(MEMBER, until).await;
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert_eq!(late, Err(HeartbeatError::Deadline));
    let (sampled, view) = next.unwrap();
    assert!(sampled >= first_until);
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
    // The cleanup deadline can precede the stored lease's expiry. Wait for
    // the server to confirm expiry before asking the old member to renew.
    let expired = tokio::time::timeout(Duration::from_millis(MEMBER_LEASE_MS), async {
        while !fixture.store.member_expiry_confirmed(MEMBER).await.unwrap() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .is_ok();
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
