use super::super::activation::membership_test_support::SampleStore;
use super::*;

impl MembershipUpdate {
    fn counters(&self) -> (u64, u64) {
        match self {
            Self::Confirmed(view) => (view.sequence, view.routing_generation),
            Self::Unavailable {
                sequence,
                routing_generation,
            } => (*sequence, *routing_generation),
        }
    }
}

fn member(id: &str, expires_at_ms: i64) -> Member {
    Member {
        instance_id: id.into(),
        protocol: super::super::super::PROTOCOL_VERSION,
        relay_address: "fixture".into(),
        expires_at_ms,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 16,
    }
}

#[tokio::test(start_paused = true)]
async fn membership_counts_implicit_expiry_and_reconfirmation() {
    let local = member("a", 1000);
    let coordinator = OwnershipCoordinator::prepare(
        Arc::new(
            crate::agent_ownership::coordination::test_support::MemoryOwnershipStore::default(),
        ),
        local.clone(),
    );
    let updates = coordinator.subscribe_membership();
    assert_eq!(updates.borrow().counters(), (0, 0));
    let started = Instant::now();
    let lease_end = started + Duration::from_secs(1);
    let mut sample = Membership {
        now_ms: 0,
        members: vec![local, member("b", 30)],
    };
    coordinator
        .publish_membership(started, &sample, lease_end)
        .unwrap();
    let MembershipUpdate::Confirmed(first) = updates.borrow().clone() else {
        panic!("expected confirmed membership");
    };
    assert_eq!(first.valid_until, started + Duration::from_millis(30));
    assert_eq!((first.sequence, first.routing_generation), (1, 1));

    sample.members.reverse();
    sample.members[0].owned_agents = 3;
    coordinator
        .publish_membership(started, &sample, lease_end)
        .unwrap();
    assert_eq!(updates.borrow().counters(), (2, 1));

    tokio::time::advance(Duration::from_millis(30)).await;
    sample.now_ms = 30;
    coordinator
        .publish_membership(Instant::now(), &sample, lease_end)
        .unwrap();
    assert_eq!(updates.borrow().counters(), (3, 3));

    coordinator.stop_admission();
    assert!(matches!(
        *updates.borrow(),
        MembershipUpdate::Unavailable { .. }
    ));
    assert_eq!(updates.borrow().counters(), (4, 4));
}

#[tokio::test(start_paused = true)]
async fn membership_watch_counts_expired_reconfirmation_with_the_same_members() {
    let local = member("local", 1000);
    let coordinator = OwnershipCoordinator::prepare(
        Arc::new(
            crate::agent_ownership::coordination::test_support::MemoryOwnershipStore::default(),
        ),
        local.clone(),
    );
    let updates = coordinator.subscribe_membership();
    let sample = sample(vec![local]);
    let started = Instant::now();
    coordinator
        .publish_membership(started, &sample, started + Duration::from_millis(30))
        .unwrap();
    assert_eq!(updates.borrow().counters(), (1, 1));

    tokio::time::advance(Duration::from_millis(30)).await;
    let now = Instant::now();
    coordinator
        .publish_membership(now, &sample, now + Duration::from_millis(30))
        .unwrap();
    assert_eq!(updates.borrow().counters(), (2, 3));
    assert!(matches!(*updates.borrow(), MembershipUpdate::Confirmed(_)));

    for expected in [(3, 4), (4, 4)] {
        coordinator.publish_membership(now, &sample, now).unwrap();
        assert!(matches!(
            *updates.borrow(),
            MembershipUpdate::Unavailable { .. }
        ));
        assert_eq!(updates.borrow().counters(), expected);
    }
}

#[tokio::test]
async fn membership_refresh_requests_are_coalesced() {
    let coordinator = OwnershipCoordinator::prepare(
        Arc::new(
            crate::agent_ownership::coordination::test_support::MemoryOwnershipStore::default(),
        ),
        member("a", 1000),
    );
    coordinator.request_membership_refresh();
    coordinator.request_membership_refresh();
    coordinator.membership_refresh_requested().await;
    assert!(
        tokio::time::timeout(Duration::ZERO, coordinator.membership_refresh_requested())
            .await
            .is_err()
    );
}

fn sample(members: Vec<Member>) -> Membership {
    Membership { now_ms: 0, members }
}

#[tokio::test(start_paused = true)]
async fn concurrent_short_grants_share_the_newly_confirmed_placement() {
    let local = member("local", 3600);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    tokio::time::advance(Duration::from_millis(1700)).await;
    let heartbeat = store.enqueue();
    let mut requests = Vec::new();
    for _ in 0..100 {
        let mut grant = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
        assert!(futures_util::poll!(&mut grant).is_pending());
        requests.push(grant);
    }
    // One redundant read would outlive every waiting receiver's lease.
    *store.next_view.lock().unwrap() =
        Some((Duration::from_millis(1500), sample(vec![local.clone()])));
    heartbeat.send(sample(vec![local])).unwrap();
    let leases = tokio::time::timeout(
        Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS),
        futures_util::future::try_join_all(requests),
    )
    .await
    .expect("all receivers should observe the completed heartbeat")
    .unwrap();
    assert_eq!(leases.len(), 100);
    assert!(leases
        .iter()
        .all(|view| view.sequence == leases[0].sequence));
    assert_eq!(store.started.available_permits(), 1);
    assert!(store.next_view.lock().unwrap().is_some());
}

#[tokio::test(start_paused = true)]
async fn a_queued_grant_must_still_refresh_a_short_peer_view() {
    let local = member("local", 3600);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    tokio::time::advance(Duration::from_millis(1700)).await;
    let heartbeat = store.enqueue();
    let mut first = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
    let mut next = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut next).is_pending());
    heartbeat
        .send(sample(vec![local.clone(), member("peer", 1000)]))
        .unwrap();
    let original = first.await.unwrap();
    let refreshed = next.await.unwrap();
    assert!(refreshed.valid_until > original.valid_until);
    assert!(refreshed.sequence > original.sequence);
    assert_eq!(store.started.available_permits(), 1);
}

#[tokio::test(start_paused = true)]
async fn grant_refresh_cannot_invalidate_a_contained_heartbeat() {
    let local = member("local", 3600);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let original = *coordinator.member_deadline.lock().unwrap();
    let renewal = store.enqueue();
    let grant = store.enqueue();
    tokio::time::advance(Duration::from_millis(1700)).await;
    let mut step = Box::pin(coordinator.maintain_step());
    assert!(futures_util::poll!(&mut step).is_pending());
    store.started.acquire().await.unwrap().forget();

    // A placement request arrives between heartbeat dispatch and confirmation.
    tokio::time::advance(Duration::from_millis(20)).await;
    grant.send(sample(vec![local.clone()])).unwrap();
    let view = coordinator
        .refresh_placement_for_grant(Duration::from_secs(2))
        .await
        .unwrap();
    renewal.send(sample(vec![local.clone()])).unwrap();
    step.await.unwrap();
    assert!(coordinator.is_ready());
    assert_eq!(view.valid_until, original);
    assert_eq!(store.started.available_permits(), 0);

    // After the step settles, an otherwise idle writer can renew a short grant.
    tokio::time::advance(Duration::from_millis(1700)).await;
    let renewed = coordinator
        .refresh_placement_for_grant(Duration::from_secs(2))
        .await
        .unwrap();
    assert!(renewed.valid_until > original + Duration::from_millis(1700));
    assert_eq!(store.started.available_permits(), 1);
}

#[tokio::test(start_paused = true)]
async fn grant_refresh_cannot_bypass_a_cancelled_heartbeat_episode() {
    let local = member("local", 3600);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let original = *coordinator.member_deadline.lock().unwrap();
    let _held = store.enqueue();
    tokio::time::advance(Duration::from_millis(1700)).await;
    let mut step = Box::pin(coordinator.maintain_step());
    assert!(futures_util::poll!(&mut step).is_pending());
    drop(step);
    store.enqueue().send(sample(vec![local])).unwrap();
    let view = coordinator
        .refresh_placement_for_grant(Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(view.valid_until, original);
    assert_eq!(store.started.available_permits(), 1);
    assert_eq!(coordinator.skipped_heartbeats.load(Ordering::Acquire), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_placement_sample_withdraws_the_view_without_renewing_the_member() {
    let local = member("local", 3600);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
        .await
        .unwrap();
    let updates = coordinator.subscribe_membership();
    let deadline = *coordinator.member_deadline.lock().unwrap();
    tokio::time::advance(Duration::from_millis(1800)).await;
    *store.next_view.lock().unwrap() = Some((
        Duration::from_millis(1100),
        Membership {
            now_ms: 2900,
            members: vec![local.clone()],
        },
    ));
    coordinator.refresh_membership_view().await.unwrap();
    assert!(matches!(
        *updates.borrow(),
        MembershipUpdate::Unavailable { .. }
    ));
    assert_eq!(*coordinator.member_deadline.lock().unwrap(), deadline);
    assert!(coordinator.is_ready());
    for members in [
        vec![],
        vec![member("local", 0)],
        vec![Member {
            draining: true,
            ..local.clone()
        }],
    ] {
        *store.next_view.lock().unwrap() = Some((Duration::ZERO, sample(members)));
        assert_eq!(
            coordinator.refresh_membership_view().await,
            Err(OwnershipError::Stale)
        );
    }
    tokio::time::sleep_until(deadline).await;
    assert!(!coordinator.is_ready());
}

#[tokio::test(start_paused = true)]
async fn contradictory_live_membership_refuses_activation_and_withdraws_heartbeat() {
    let local = member("local", 10_000);
    let peer = member("peer", 10_000);
    let contradictory = sample(vec![
        local.clone(),
        peer.clone(),
        Member {
            draining: true,
            ..peer.clone()
        },
    ]);
    let invalid_store = SampleStore::new(contradictory.clone());
    let invalid = OwnershipCoordinator::prepare(invalid_store, local.clone());
    let updates = invalid.subscribe_membership();
    assert!(matches!(
        invalid.activate().await,
        Err(OwnershipError::Invalid(_))
    ));
    assert!(!invalid.is_registered());
    assert!(matches!(
        *updates.borrow(),
        MembershipUpdate::Unavailable { .. }
    ));

    let store = SampleStore::new(sample(vec![local.clone(), peer]));
    let coordinator = OwnershipCoordinator::register(store.clone(), local)
        .await
        .unwrap();
    let updates = coordinator.subscribe_membership();
    assert!(matches!(*updates.borrow(), MembershipUpdate::Confirmed(_)));
    store.enqueue().send(contradictory).unwrap();
    assert!(matches!(
        coordinator.maintain().await,
        Err(OwnershipError::Invalid(_))
    ));
    assert!(!coordinator.is_ready());
    assert_eq!(updates.borrow().counters(), (2, 2));
}

#[tokio::test(start_paused = true)]
async fn membership_publication_checks_live_duplicates_before_deadline_overflow() {
    let local = member("local", i64::MIN + 2);
    let coordinator = OwnershipCoordinator::prepare(
        Arc::new(
            crate::agent_ownership::coordination::test_support::MemoryOwnershipStore::default(),
        ),
        local.clone(),
    );
    let updates = coordinator.subscribe_membership();
    let now = Instant::now();
    let lease_end = now + Duration::from_secs(1);
    let _member_lock = coordinator.member_deadline.lock().unwrap();
    let mut membership = Membership {
        now_ms: i64::MIN,
        members: vec![
            member("peer", i64::MAX),
            local,
            Member {
                draining: true,
                ..member("peer", i64::MIN + 1)
            },
        ],
    };

    assert_eq!(
        coordinator.publish_membership(now, &membership, lease_end),
        Err(OwnershipError::Invalid(
            "duplicate live member incarnation".into(),
        ))
    );
    assert_eq!(updates.borrow().counters(), (0, 0));

    membership.members[2].expires_at_ms = membership.now_ms;
    assert_eq!(
        coordinator.publish_membership(now, &membership, lease_end),
        Err(OwnershipError::Stale)
    );
    assert_eq!(updates.borrow().counters(), (0, 0));

    membership.members[0].expires_at_ms = i64::MIN + 3;
    coordinator
        .publish_membership(now, &membership, lease_end)
        .unwrap();
    let MembershipUpdate::Confirmed(view) = &*updates.borrow() else {
        panic!("expected confirmed membership");
    };
    assert_eq!(view.valid_until, now + Duration::from_millis(2));
    assert_eq!((view.sequence, view.routing_generation), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn membership_publication_ignores_only_a_strictly_older_sample() {
    let local = member("local", 10_000);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register(store, local.clone())
        .await
        .unwrap();
    let updates = coordinator.subscribe_membership();
    let MembershipUpdate::Confirmed(view) = updates.borrow().clone() else {
        panic!("registration must publish membership");
    };
    let duplicate = sample(vec![local.clone(), local]);
    let deadline = coordinator.member_deadline.lock().unwrap();

    coordinator
        .publish_membership(
            view.sample_started_at - Duration::from_nanos(1),
            &duplicate,
            *deadline,
        )
        .unwrap();
    assert_eq!(
        updates.borrow().counters(),
        (view.sequence, view.routing_generation)
    );
    assert_eq!(
        coordinator.publish_membership(view.sample_started_at, &duplicate, *deadline),
        Err(OwnershipError::Invalid(
            "duplicate live member incarnation".into()
        )),
    );
    assert_eq!(
        updates.borrow().counters(),
        (view.sequence, view.routing_generation)
    );
}

#[tokio::test(start_paused = true)]
async fn overlapping_non_batch_heartbeats_cannot_publish_out_of_order() {
    let local = member("local", 10_000);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
        .await
        .unwrap();
    let updates = coordinator.subscribe_membership();
    let old = store.enqueue();
    store
        .enqueue()
        .send(sample(vec![local.clone(), member("newer", 19_000)]))
        .unwrap();

    let first = tokio::spawn({
        let coordinator = coordinator.clone();
        async move { coordinator.maintain().await }
    });
    store.started.acquire().await.unwrap().forget();
    let mut second = Box::pin(coordinator.maintain());
    assert!(futures_util::poll!(&mut second).is_pending());
    assert_eq!(store.started.available_permits(), 0);

    old.send(sample(vec![local, member("older", 13_000)]))
        .unwrap();
    first.await.unwrap().unwrap();
    assert_eq!(updates.borrow().counters(), (2, 2));
    second.await.unwrap();
    let MembershipUpdate::Confirmed(current) = updates.borrow().clone() else {
        panic!("expected confirmed membership");
    };
    assert_eq!(eligible_ids(&current.membership), ["local", "newer"]);
    assert_eq!((current.sequence, current.routing_generation), (3, 3));
}

#[tokio::test(start_paused = true)]
async fn durable_drain_and_legacy_renewal_dispatch_in_order() {
    for renewal_first in [false, true] {
        let local = member("local", 10_000);
        let mut stopped = local.clone();
        stopped.draining = true;
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coord = OwnershipCoordinator::register(store.clone(), local.clone())
            .await
            .unwrap();
        let mut tick = Box::pin(coord.maintain_legacy_confirmed());
        let mut drain = Box::pin(coord.confirm_draining(Instant::now() + Duration::from_secs(2)));
        let first = store.enqueue();
        if renewal_first {
            let next = store.enqueue();
            assert!(futures_util::poll!(&mut tick).is_pending());
            assert!(futures_util::poll!(&mut drain).is_pending());
            assert_eq!(
                store.started.available_permits(),
                1,
                "drain raced the renewal at the store"
            );
            first.send(sample(vec![local])).unwrap();
            assert!(tick.await.unwrap().is_none());
            next.send(sample(vec![stopped])).unwrap();
            drain.await.unwrap();
            assert_eq!(store.started.available_permits(), 2);
        } else {
            assert!(futures_util::poll!(&mut drain).is_pending());
            first.send(sample(vec![stopped])).unwrap();
            drain.await.unwrap();
            assert!(tick.await.unwrap().is_none());
            assert_eq!(store.started.available_permits(), 1);
        }
        assert!(!*coord.failure_signal().borrow());
        assert!(matches!(
            *coord.subscribe_membership().borrow(),
            MembershipUpdate::Unavailable { .. }
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn planned_stop_still_requires_a_valid_member_reply() {
    let local = member("local", 10_000);
    let mut draining = local.clone();
    draining.draining = true;
    let mut incompatible = local.clone();
    incompatible.protocol += 1;
    for (reply, error) in [
        (vec![local.clone()], None),
        (vec![draining], Some(OwnershipError::Stale)),
        (vec![], Some(OwnershipError::Stale)),
        (vec![member("local", 0)], Some(OwnershipError::Stale)),
        (
            vec![incompatible],
            Some(OwnershipError::IncompatibleProtocol),
        ),
        (
            vec![local.clone(), local.clone()],
            Some(OwnershipError::Invalid(
                "duplicate local member incarnation".into(),
            )),
        ),
    ] {
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
            .await
            .unwrap();
        let send = store.enqueue();
        let mut tick = Box::pin(coordinator.maintain_legacy_confirmed());
        assert!(futures_util::poll!(&mut tick).is_pending());
        coordinator.stop_admission();
        send.send(sample(reply)).unwrap();
        let result = tick.await;
        assert_eq!(*coordinator.failure_signal().borrow(), error.is_some());
        match error {
            Some(error) => assert!(matches!(result, Err(actual) if actual == error)),
            None => assert!(matches!(result, Ok(None))),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn independent_read_across_primary_clocks_cannot_extend_confirmed_authority() {
    let local = member("local", 13_600);
    let store = SampleStore::new(Membership {
        now_ms: 10_000,
        members: vec![local.clone()],
    });
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let updates = coordinator.subscribe_membership();
    let MembershipUpdate::Confirmed(original) = updates.borrow().clone() else {
        panic!("registration must confirm the original member");
    };
    let cutoff = original.valid_until;
    tokio::time::advance(Duration::from_millis(1_000)).await;
    // Both independent reads see the same durable expiry. A lagging primary
    // projects too much lifetime, and a leading primary shortens placement.
    for server_now_ms in [9_000, 12_000] {
        *store.next_view.lock().unwrap() = Some((
            Duration::ZERO,
            Membership {
                now_ms: server_now_ms,
                members: vec![local.clone()],
            },
        ));
        coordinator.refresh_membership_view().await.unwrap();
        let MembershipUpdate::Confirmed(view) = updates.borrow().clone() else {
            panic!("the sample still contains a live member");
        };
        let projected = view.sample_started_at
            + Duration::from_millis((local.expires_at_ms - server_now_ms) as u64);
        assert_eq!(view.valid_until, cutoff.min(projected));
        assert_eq!(view.valid_until == cutoff, server_now_ms == 9_000);
        assert!(coordinator.is_ready());
    }
    tokio::time::sleep_until(cutoff).await;
    assert!(!coordinator.is_ready());
    assert_eq!(
        coordinator.refresh_membership_view().await,
        Err(OwnershipError::Stale)
    );
}

#[tokio::test(start_paused = true)]
async fn foreign_prompt_preference_obeys_capacity_and_exact_view_expiry() {
    let store = Arc::new(
        crate::agent_ownership::coordination::test_support::MemoryOwnershipStore::default(),
    );
    let local = member("manager", 1000);
    let coordinator = OwnershipCoordinator::register(store, local.clone())
        .await
        .unwrap();
    let id = AgentId("unowned".into());
    let parent = (0..64)
        .map(|candidate| cma_types::SandboxId(format!("fixture-parent-{candidate}")))
        .find(|parent| cma_types::operation_keys::sandbox_shard_id(parent.as_str()) % 2 == 1)
        .expect("fixture with the peer's bucket");
    let mut sample = Membership {
        now_ms: 0,
        members: vec![
            local,
            Member {
                instance_id: "peer".into(),
                protocol: super::super::super::PROTOCOL_VERSION,
                relay_address: "fixture".into(),
                expires_at_ms: 30,
                draining: false,
                owned_agents: 1,
                max_owned_agents: 1,
            },
        ],
    };
    let started = tokio::time::Instant::now();
    let lease_end = started + Duration::from_secs(1);
    coordinator
        .publish_membership(started, &sample, lease_end)
        .unwrap();
    assert!(!coordinator.defer_unowned_prompt(&id, &parent));

    sample.members[1].owned_agents = 0;
    coordinator
        .publish_membership(started, &sample, lease_end)
        .unwrap();
    tokio::time::advance(Duration::from_millis(29)).await;
    assert!(coordinator.defer_unowned_prompt(&id, &parent));
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(!coordinator.defer_unowned_prompt(&id, &parent));

    // The view can expire before its preferred peer's own store lease.
    let started = Instant::now();
    let cutoff = started + Duration::from_millis(30);
    sample.members[1].expires_at_ms = 60;
    coordinator
        .publish_membership(started, &sample, cutoff)
        .unwrap();
    let tick = Duration::from_nanos(1);
    tokio::time::advance(Duration::from_millis(30) - tick).await;
    assert!(coordinator.defer_unowned_prompt(&id, &parent));
    tokio::time::advance(tick).await;
    assert_eq!(Instant::now(), cutoff);
    assert!(!coordinator.defer_unowned_prompt(&id, &parent));
}

#[tokio::test(start_paused = true)]
async fn grant_refresh_renews_when_local_headroom_equals_the_requested_minimum() {
    let local = member("local", 4000);
    let store = SampleStore::new(sample(vec![local.clone()]));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        local.clone(),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let minimum = Duration::from_secs(2);
    let original = *coordinator.member_deadline.lock().unwrap();
    tokio::time::advance(original.duration_since(Instant::now()) - minimum).await;
    assert_eq!(original.duration_since(Instant::now()), minimum);
    store.enqueue().send(sample(vec![local])).unwrap();

    let refreshed = coordinator
        .refresh_placement_for_grant(minimum)
        .await
        .unwrap();
    assert!(refreshed.valid_until > original);
    assert_eq!(store.started.available_permits(), 1);
}

#[tokio::test(start_paused = true)]
async fn grant_refresh_refuses_a_superseding_view_at_its_cutoff() {
    let local = member("local", 4_000);
    let original = sample(vec![local.clone()]);
    let store = SampleStore::new(original.clone());
    let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
        .await
        .unwrap();

    *store.next_view.lock().unwrap() = Some((Duration::from_millis(10), original));
    let mut grant = Box::pin(coordinator.refresh_placement_for_grant(Duration::ZERO));
    assert!(futures_util::poll!(&mut grant).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;
    let started = Instant::now();
    let local_deadline = *coordinator.member_deadline.lock().unwrap();
    coordinator
        .publish_membership(
            started,
            &sample(vec![local, member("peer", 10)]),
            local_deadline,
        )
        .unwrap();
    let cutoff = started + Duration::from_millis(10);
    assert!(matches!(&*coordinator.membership_updates.borrow(),
        MembershipUpdate::Confirmed(view) if view.valid_until == cutoff));

    tokio::time::advance(Duration::from_millis(10)).await;
    assert_eq!(Instant::now(), cutoff);
    assert!(matches!(grant.await, Err(OwnershipError::Stale)));
}
