use super::*;
use layer2_core::agent_ownership::MembershipUpdate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delay {
    MemberWrite,
    MajorityRead,
}

fn confirmed_until(manager: &Manager) -> Instant {
    match &*manager.coordinator.subscribe_membership().borrow() {
        MembershipUpdate::Confirmed(view) => {
            let own = view
                .membership
                .members
                .iter()
                .find(|member| member.instance_id == manager.coordinator.instance_id)
                .unwrap();
            let remaining = u64::try_from(own.expires_at_ms - view.membership.now_ms).unwrap();
            view.sample_started_at + Duration::from_millis(remaining)
        }
        _ => panic!("expected a confirmed membership"),
    }
}

async fn fault_one(manager: &Manager, command: &str, mut effect: Document) -> i64 {
    effect.insert(
        "appName",
        format!(
            "{}-{}",
            manager.store.database.name(),
            manager.coordinator.instance_id
        ),
    );
    effect.insert("namespace", manager.store.members.namespace().to_string());
    effect.insert("failCommands", vec![command]);
    let reply = manager
        .store
        .client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1}, "data": effect
        })
        .await
        .unwrap();
    reply
        .get_i64("count")
        .or_else(|_| reply.get_i32("count").map(i64::from))
        .unwrap()
}

async fn observe_decision(
    manager: &Manager,
    old_until: Instant,
    retry_read_ms: Option<i32>,
) -> (bool, usize, Instant) {
    let mut retries = 0;
    let mut retry_fault = None;
    loop {
        match manager.coordinator.maintain_step().await {
            Ok(MaintenanceStep::Confirmed { .. }) => {
                if let Some(count) = retry_fault {
                    manager.store.client.database("admin").run_command(doc! {
                        "waitForFailPoint": "failCommand", "timesEntered": count, "maxTimeMS": 500
                    }).await.unwrap();
                }
                assert!(manager.coordinator.is_ready());
                assert!(confirmed_until(manager) > Instant::now());
                return (true, retries, Instant::now());
            }
            Ok(MaintenanceStep::RetryAt(next)) => {
                assert_eq!(confirmed_until(manager), old_until);
                if retries == 0 {
                    if let Some(ms) = retry_read_ms {
                        retry_fault = Some(
                            fault_one(
                                manager,
                                "find",
                                doc! {"blockConnection": true, "blockTimeMS": ms},
                            )
                            .await
                                + 1,
                        );
                    }
                }
                retries += 1;
                tokio::time::sleep_until(next).await;
            }
            Err(OwnershipError::Stale) => {
                assert!(Instant::now() >= old_until);
                assert!(*manager.coordinator.failure_signal().borrow());
                assert!(!manager.coordinator.is_ready());
                assert!(manager.agents.iter().all(|agent| !agent.is_current()));
                return (false, retries, Instant::now());
            }
            Ok(MaintenanceStep::Draining) => panic!("unexpected drain"),
            Err(error) => panic!("unexpected failure: {error:?}"),
        }
    }
}

async fn peer_ticks(manager: &Manager, mut stop: tokio::sync::watch::Receiver<bool>) -> usize {
    let mut confirmed = 0;
    loop {
        let tokens: Vec<_> = manager
            .agents
            .iter()
            .map(|agent| agent.token.clone())
            .collect();
        let (next, renewal, effect) = tokio::join!(
            manager.confirm_maintenance(),
            manager.store.renew_batch(&tokens),
            manager.effect(&tokens[0], None),
        );
        assert!(
            matches!(renewal.unwrap(), RenewalBatch::Committed(ref leases) if leases.len() == tokens.len())
        );
        if !effect {
            assert!(manager.effect(&tokens[0], None).await);
        }
        confirmed += 1;
        tokio::select! {
            _ = tokio::time::sleep_until(next) => (),
            _ = stop.wait_for(|finished| *finished) => return confirmed,
        }
    }
}

async fn delayed_case(
    phase: Delay,
    delay_ms: u64,
    retry_headroom_ms: Option<u64>,
    retry_read_ms: Option<i32>,
) {
    let managers = managers(6).await;
    let target = &managers[0];
    let baseline = join_all(managers.iter().map(Manager::confirm_maintenance)).await;
    let old_until = confirmed_until(target);
    let id = &target.coordinator.instance_id;
    let read_expiry = || async {
        target
            .store
            .members
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap()
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis()
    };
    let baseline_expiry = read_expiry().await;
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let peers = join_all(
        managers[1..]
            .iter()
            .map(|peer| peer_ticks(peer, stopped.clone())),
    );
    let target_case = async {
        tokio::time::sleep_until(baseline[0]).await;
        if let Some(ms) = retry_headroom_ms {
            // Establish a genuine transient retry, then position this test caller
            // at the specified amount of the existing confirmed lease remaining.
            // This conditions the retry window independently of how time was lost.
            fault_one(target, "findAndModify", doc! {"errorCode": 50}).await;
            let Ok(MaintenanceStep::RetryAt(next)) = target.coordinator.maintain_step().await
            else {
                panic!("one transient command refusal must enter bounded retry");
            };
            assert_eq!(confirmed_until(target), old_until);
            let start = old_until - Duration::from_millis(ms);
            assert!(next <= start);
            tokio::time::sleep_until(start).await;
        }

        let delay = Duration::from_millis(delay_ms);
        let result = match phase {
            Delay::MemberWrite => {
                // Remote effects still write the member for mixed-version drains.
                let remote = &managers[1].store;
                let token = &target.agents[0].token;
                let permit = remote
                    .admit_member_write(
                        id,
                        Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
                        "agent_effect",
                    )
                    .await
                    .unwrap()
                    .unwrap();
                let mut session = crate::store::transaction_terminal::GuardedSession::from(
                    remote.client.start_session().await.unwrap(),
                );
                let admitted = AdmittedTransaction::new(permit, &session);
                let (locked, lock_acquired) = tokio::sync::oneshot::channel();
                let hold_lock = with_member_permit(Some(admitted), async {
                    start_transaction(&mut session).await.unwrap();
                    remote
                        .fence_transaction_typed(token, &mut session)
                        .await
                        .map_err(FenceError::into_store)
                        .unwrap();
                    let started = Instant::now();
                    locked.send(started).unwrap();
                    tokio::time::sleep_until(started + delay).await;
                    session.abort_guarded().await.unwrap();
                });
                let (decision, ()) = tokio::join!(
                    async {
                        let started = lock_acquired.await.unwrap();
                        (
                            started,
                            observe_decision(target, old_until, retry_read_ms).await,
                        )
                    },
                    hold_lock
                );
                decision
            }
            Delay::MajorityRead => {
                let prior = fault_one(
                    target,
                    "find",
                    doc! {"blockConnection": true, "blockTimeMS": delay_ms as i32},
                )
                .await;
                let started = Instant::now();
                let outcome = observe_decision(target, old_until, retry_read_ms).await;
                target.store.client.database("admin").run_command(doc! {
                    "waitForFailPoint": "failCommand", "timesEntered": prior + 1, "maxTimeMS": 1_000
                }).await.unwrap();
                (started, outcome)
            }
        };
        stop.send_replace(true);
        result
    };
    let ((started, (confirmed, retries, decided)), peers) = tokio::join!(target_case, peers);
    let current_owners = target
        .agents
        .iter()
        .filter(|agent| agent.is_current())
        .count();
    let expiry_change = read_expiry().await - baseline_expiry;
    let headroom = old_until.saturating_duration_since(started).as_millis();
    eprintln!("phase={phase:?} delay_ms={delay_ms} retry_read_ms={retry_read_ms:?} retry_window_ms={retry_headroom_ms:?} headroom_ms={headroom} decision_ms={} confirmed={confirmed} retries={retries} db_expiry_delta_ms={expiry_change} current_owners={current_owners} peer_ticks={peers:?}", (decided - started).as_millis());
    assert!(peers.iter().all(|count| *count > 0));
    if retry_read_ms.is_some() && retry_headroom_ms.is_none() {
        assert!(retries >= 1 && confirmed);
        assert_eq!(current_owners, 6);
    }
    if delay_ms <= 160 {
        assert_eq!(current_owners, target.agents.len());
    }
    if delay_ms <= 160 || (delay_ms == 1300 && retry_headroom_ms.is_none()) {
        assert!(confirmed);
    }
    if phase == Delay::MemberWrite && delay_ms == 3000 && retry_headroom_ms.is_none() {
        assert!(retries >= 1 && confirmed);
        assert_eq!(current_owners, 6);
        assert!(expiry_change > 0);
    }
    if retry_headroom_ms.is_some()
        && (delay_ms == 1300 || phase == Delay::MemberWrite && delay_ms == 3000)
    {
        assert!(!confirmed);
        match phase {
            Delay::MemberWrite => assert_eq!(expiry_change, 0),
            Delay::MajorityRead => assert!(expiry_change > 0),
        }
    }
    for manager in &managers {
        for authority in &manager.agents {
            let row = manager
                .store
                .owners
                .find_one(doc! {"_id": authority.token.agent_id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(owner_from(&row).unwrap().token, authority.token);
        }
    }
    target.store.database.drop().await.unwrap();
}

async fn matrix(phase: Delay) {
    assert_eq!(
        std::env::var("CHRONO_TEST_MONGODB_URI").unwrap(),
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("use the same disposable failpoint replica")
    );
    for delay in [80, 160, 1050, 1300, 3000] {
        delayed_case(phase, delay, None, None).await;
    }
    for headroom in [1000, 1190] {
        for delay in [160, 1050, 1300] {
            delayed_case(phase, delay, Some(headroom), None).await;
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo replica set"]
async fn scoped_member_write_delay_under_four_member_maintenance() {
    matrix(Delay::MemberWrite).await;
    delayed_case(Delay::MemberWrite, 3000, Some(1190), None).await;
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo replica set"]
async fn scoped_majority_read_delay_under_four_member_maintenance() {
    matrix(Delay::MajorityRead).await;
}

#[tokio::test]
#[ignore = "requires disposable failpoint-enabled Mongo replica set"]
async fn stalled_majority_read_retries_with_one_typical_read() {
    assert_eq!(
        std::env::var("CHRONO_TEST_MONGODB_URI").unwrap(),
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap()
    );
    delayed_case(
        Delay::MajorityRead,
        STORE_DEADLINE_MS + 500,
        None,
        Some(160),
    )
    .await;
}
