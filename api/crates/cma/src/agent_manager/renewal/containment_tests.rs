use super::*;
use layer2_core::agent_ownership::{MaintenancePolicy, RetirementIntent};

#[tokio::test(start_paused = true)]
async fn membership_renewal_starts_at_three_seconds_in_both_modes() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = DelayedStore::new(Duration::ZERO);
        let coordinator =
            OwnershipCoordinator::register_with_policy(store.clone(), test_member(), false, policy)
                .await
                .unwrap();
        let started = Instant::now();
        let mut renewal = Box::pin(run(coordinator, |_| async { Ok(()) }));
        assert!(futures_util::poll!(&mut renewal).is_pending());
        tokio::time::advance(Duration::from_millis(2_999)).await;
        assert!(futures_util::poll!(&mut renewal).is_pending());
        assert_eq!(store.heartbeat_attempts(), 0);
        tokio::time::advance(Duration::from_millis(1)).await;
        assert!(futures_util::poll!(&mut renewal).is_pending());
        assert_eq!(
            *store.heartbeat_starts.lock().unwrap(),
            [started + Duration::from_secs(3)]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn batch_drain_settles_a_refused_acquisition_without_publishing_its_owner() {
    let store = DelayedStore::new(Duration::ZERO);
    let coordinator = OwnershipCoordinator::prepare_with_policy_options(
        store.clone(),
        test_member(),
        false,
        MaintenancePolicy::ContainFailures,
        true,
    );
    coordinator.activate().await.unwrap();
    let id = AgentId("pending".into());
    let target = store.placement_target(&id).await.unwrap().unwrap();
    store
        .inner
        .set_parent(id.clone(), layer2_core::SandboxId("changed".into()));
    assert!(matches!(
        coordinator.acquire_target(&target).await,
        Err(OwnershipError::Stale)
    ));
    // The caller disconnects just after the coordinator takes custody.
    {
        let pending = coordinator.acquire_target(&target);
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
    }
    coordinator.stop_admission();
    coordinator
        .quiesce_drain(Instant::now() + Duration::from_secs(1))
        .await
        .unwrap();
    assert!(store.owner(&id).await.unwrap().is_none());
    assert!(coordinator.owned().await.is_empty());
    assert!(matches!(
        coordinator.acquire(&id).await,
        Err(OwnershipError::Stale)
    ));
}

#[tokio::test(start_paused = true)]
async fn recovery_keeps_the_renewal_receipt_but_an_aborted_write_stays_unconfirmed() {
    use layer2_core::sandbox::store::InMemorySandboxStore;

    for abort in [false, true] {
        let store = DelayedStore::new(Duration::from_millis(250));
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            test_member(),
            false,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        let manager = AgentManager::for_test(
            coordinator.clone(),
            Arc::new(InMemorySandboxStore::default()),
            Arc::new(LiveAgentRegistry::default()),
        );
        manager
            .register_lifecycle(crate::agent_lifecycle::LifecycleDrain::new(1))
            .unwrap();
        let id = AgentId("recovering".into());
        let authority = coordinator.acquire(&id).await.unwrap().unwrap();
        tokio::time::advance(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
        // Drop the supervisor's waiter after the heartbeat, during renewal.
        assert!(
            tokio::time::timeout(Duration::from_millis(100), coordinator.maintain())
                .await
                .is_err()
        );
        manager.stop_admission();
        let until = Instant::now() + Duration::from_secs(2);
        if abort {
            coordinator.abort_operations_until(until).await.unwrap();
        }
        manager.join_recovering_supervisor(until).await.unwrap();
        let result = coordinator.quiesce_drain(until).await;
        assert_eq!(result.is_err(), abort);
        assert_eq!(
            store.calls.lock().unwrap().contains_key(id.as_str()),
            !abort
        );
        assert!(!authority.is_current());
        assert!(coordinator.local(&id).await.is_none());
        assert_eq!(
            store.owner(&id).await.unwrap().unwrap().token,
            authority.token
        );
    }
}

#[tokio::test(start_paused = true)]
async fn periodic_cleanup_progresses_while_heartbeat_is_unavailable() {
    let store = DelayedStore::new(Duration::from_millis(25));
    store.unavailable_heartbeats.store(20, Ordering::SeqCst);
    store.heartbeat_delay_ms.store(1_900, Ordering::SeqCst);
    let coordinator = OwnershipCoordinator::register_with_policy(
        store,
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let mut pending = Vec::new();
    for index in 0..9 {
        let authority = coordinator
            .acquire(&AgentId(format!("pending-{index}")))
            .await
            .unwrap()
            .unwrap();
        authority
            .begin_retirement(RetirementIntent::Inactive)
            .unwrap();
        pending.push(authority);
    }
    let observations = Arc::new(Mutex::new(Vec::new()));
    let started = Instant::now();
    let running = tokio::spawn(run(coordinator.clone(), {
        let coordinator = coordinator.clone();
        let observations = observations.clone();
        move |_| {
            let coordinator = coordinator.clone();
            let observations = observations.clone();
            async move {
                let batch = coordinator.cancelled_receivers().await;
                observations.lock().unwrap().push((
                    Instant::now(),
                    batch
                        .into_iter()
                        .map(|a| a.token.agent_id.clone())
                        .collect::<Vec<_>>(),
                ));
                Ok(())
            }
        }
    }));
    tokio::time::sleep(Duration::from_millis(9_001)).await;
    let observations = observations.lock().unwrap().clone();
    assert!(observations.len() >= 3);
    let period = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    assert_eq!(observations[0].0 - started, period);
    let seen: std::collections::BTreeSet<_> = observations
        .iter()
        .flat_map(|(_, ids)| ids.iter().cloned())
        .collect();
    assert_eq!(seen.len(), 9);
    for pair in observations.windows(2) {
        assert!(pair[1].0 - pair[0].0 <= period);
    }
    assert!(coordinator.is_ready());
    assert!(pending.iter().all(|authority| !authority.is_current()));
    coordinator.stop_admission();
    running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn membership_refresh_and_peer_expiry_publish_between_heartbeats() {
    let store = DelayedStore::new(Duration::ZERO);
    let peer = |id: &str| Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://fixture.invalid:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    };
    store.register(peer("expiring")).await.unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let coordinator = coordinator(store.clone()).await;
    let mut updates = coordinator.subscribe_membership();
    let MembershipUpdate::Confirmed(initial) = updates.borrow().clone() else {
        panic!("registration did not publish a confirmed view");
    };
    let running = tokio::spawn(run(coordinator.clone(), |_| std::future::pending()));
    store.register(peer("new")).await.unwrap();
    coordinator.request_membership_refresh();
    coordinator.request_membership_refresh();
    let requested = tokio::time::timeout(
        Duration::from_millis(100),
        updates.wait_for(|update| {
            matches!(update, MembershipUpdate::Confirmed(view)
            if view.membership.members.iter().any(|member| member.instance_id == "new"))
        }),
    )
    .await
    .expect("request waits less than one heartbeat")
    .unwrap()
    .clone();
    let MembershipUpdate::Confirmed(requested) = requested else {
        panic!("expected refreshed membership");
    };
    assert_eq!(requested.sequence, initial.sequence + 1);
    assert_eq!(requested.valid_until, initial.valid_until);
    assert!(!store.calls.lock().unwrap().contains_key("membership"));

    let fresh = tokio::time::timeout_at(
        initial.valid_until + Duration::from_millis(100),
        updates.wait_for(|update| {
            matches!(update, MembershipUpdate::Confirmed(view)
            if view.valid_until > initial.valid_until
                && !view.membership.members.iter().any(|member| {
                    member.instance_id == "expiring" && member.is_live(view.membership.now_ms)
                }))
        }),
    )
    .await
    .expect("expiry refresh cannot wait for the next heartbeat")
    .unwrap()
    .clone();
    let MembershipUpdate::Confirmed(fresh) = fresh else {
        panic!("expected a replacement view");
    };
    assert!(fresh.routing_generation >= requested.routing_generation + 2);
    coordinator.stop_admission();
    running.await.unwrap().unwrap();
    assert!(matches!(
        *updates.borrow(),
        MembershipUpdate::Unavailable { .. }
    ));
}
