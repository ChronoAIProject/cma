use std::time::Duration;

use crate::agent_ownership::{test_support::MemoryOwnershipStore, PROTOCOL_VERSION};
use cma_sandbox_domain::placement::{ScopedCandidate, ScopedCursor};
use cma_types::SHARD_BUCKET_COUNT;

use super::*;

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://example.invalid".into(),
        expires_at_ms: 10_000,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 10,
    }
}

fn sample(
    started: Instant,
    sequence: u64,
    routing_generation: u64,
    members: Vec<Member>,
) -> MembershipUpdate {
    MembershipUpdate::Confirmed(ConfirmedMembership {
        sequence,
        routing_generation,
        membership: Membership { now_ms: 1, members },
        sample_started_at: started,
        valid_until: started + Duration::from_secs(8),
    })
}

#[test]
fn standalone_dispatch_requires_an_explicit_confirmed_local_member() {
    let now = Instant::now();
    for members in [
        vec![],
        vec![member("peer")],
        vec![member("local"), member("peer")],
    ] {
        let (router, dispatch) = DispatchRouting::standalone("local".into());
        assert!(matches!(
            router.replace_membership(&sample(now, 1, 1, members), now),
            Err(OwnershipError::Invalid(_))
        ));
        assert!(dispatch.snapshot(now).is_none());
    }
}

#[test]
fn standalone_dispatch_refuses_membership_expired_while_waiting_for_publication() {
    use std::sync::mpsc::{sync_channel, RecvTimeoutError};

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (router, dispatch) = DispatchRouting::standalone("local".into());
    let now = Instant::now();
    router
        .replace_membership(&sample(now, 1, 1, vec![member("local")]), now)
        .unwrap();
    let deadline = dispatch.snapshot(now).unwrap().valid_until();
    assert_eq!(Instant::now(), now);
    assert!(dispatch.snapshot(deadline).is_none());

    let (calling, wait_for_call) = sync_channel(0);
    let (finished, wait_for_snapshot) = sync_channel(1);
    let handle = runtime.handle().clone();
    std::thread::scope(|scope| {
        let publication = router.published.lock().unwrap();
        scope.spawn(move || {
            let _entered = handle.enter();
            calling.send(()).unwrap();
            finished.send(dispatch.snapshot(now).is_none()).unwrap();
        });
        wait_for_call.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            wait_for_snapshot.recv_timeout(Duration::from_millis(50)),
            Err(RecvTimeoutError::Timeout),
        );
        runtime.block_on(tokio::time::advance(deadline - now));
        drop(publication);
        assert!(wait_for_snapshot
            .recv_timeout(Duration::from_secs(2))
            .unwrap());
    });
}

#[tokio::test(start_paused = true)]
async fn standalone_scheduler_handles_see_reconfirmation_and_synchronous_drain() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let bucket_count = || {
        metrics.render().lines().find_map(|line| {
            line.strip_prefix("cma_shard_owned_buckets ")
                .map(|count| count.parse::<usize>().unwrap())
        })
    };
    let (router, dispatch) = DispatchRouting::standalone("local".into());
    let held = dispatch.clone();
    assert!(held.snapshot(Instant::now()).is_none());
    let started = Instant::now();
    router
        .replace_membership(&sample(started, 1, 1, vec![member("local")]), started)
        .unwrap();
    let initial = held.snapshot(started).unwrap();
    assert_eq!(initial.my_assigned_buckets().len(), BUCKETS);
    assert_eq!(bucket_count(), Some(BUCKETS));

    tokio::time::advance(Duration::from_secs(8)).await;
    let renewed = Instant::now();
    assert!(held.snapshot(renewed).is_none());
    assert_eq!(bucket_count(), Some(0));
    let change = router
        .replace_membership(&sample(renewed, 2, 1, vec![member("local")]), renewed)
        .unwrap();
    assert!(change.wake_local_lanes);
    let restored = held.snapshot(renewed).unwrap();
    assert_eq!(restored.my_assigned_buckets().len(), BUCKETS);
    assert_eq!(bucket_count(), Some(BUCKETS));
    assert_ne!(restored.placement_revision(), initial.placement_revision());

    router.drain();
    assert!(held.snapshot(renewed).is_none());
    let drained_revision = router.published.lock().unwrap().revision;
    router.drain();
    assert_eq!(router.published.lock().unwrap().revision, drained_revision);
    assert!(held.snapshot(renewed).is_none());
    assert!(matches!(
        router.replace_membership(&sample(renewed, 3, 2, vec![member("local")]), renewed),
        Err(OwnershipError::Stale)
    ));
    assert!(dispatch.snapshot(renewed).is_none());
    assert_eq!(bucket_count(), Some(0));
}

#[tokio::test(start_paused = true)]
async fn same_generation_heartbeat_keeps_dispatch_live_before_the_router_task_runs() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = OwnershipCoordinator::register(store, member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let dispatch = DispatchRouting::new(owner.clone(), router.clone());
    let membership = owner.subscribe_membership();
    router
        .replace_membership(&membership.borrow(), Instant::now())
        .unwrap();
    let original = dispatch.snapshot(Instant::now()).unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    owner.maintain().await.unwrap();
    let MembershipUpdate::Confirmed(fresh) = membership.borrow().clone() else {
        panic!("heartbeat did not confirm membership");
    };
    assert_eq!(fresh.routing_generation, original.routing_generation);
    assert!(fresh.valid_until > original.valid_until());

    // The coordinator has confirmed the same topology. The asynchronous
    // membership consumer has not polled its watch yet.
    tokio::time::advance(original.valid_until() - Instant::now()).await;
    assert!(owner.is_ready());
    let current = dispatch
        .snapshot(Instant::now())
        .expect("confirmed renewal");
    assert_eq!(current.placement_revision(), original.placement_revision());
    assert_eq!(current.valid_until(), fresh.valid_until);
    assert_eq!(current.sample_sequence(), fresh.sequence);
    assert_eq!(
        router
            .replace_membership(&membership.borrow(), Instant::now())
            .unwrap(),
        PlacementChange::default()
    );
    tokio::time::advance(fresh.valid_until - Instant::now()).await;
    assert!(dispatch.snapshot(Instant::now()).is_none());
}

#[tokio::test(start_paused = true)]
async fn heartbeat_cannot_skip_reassignment_or_restore_a_drained_router() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = OwnershipCoordinator::register(store.clone(), member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let dispatch = DispatchRouting::new(owner.clone(), router.clone());
    let membership = owner.subscribe_membership();
    router
        .replace_membership(&membership.borrow(), Instant::now())
        .unwrap();
    let original = dispatch.snapshot(Instant::now()).unwrap();
    let _peer = OwnershipCoordinator::register(store, member("b"))
        .await
        .unwrap();
    owner.maintain().await.unwrap();
    assert!(dispatch.snapshot(Instant::now()).is_none());
    assert!(
        router
            .replace_membership(&membership.borrow(), Instant::now())
            .unwrap()
            .revised
    );
    let revised = dispatch.snapshot(Instant::now()).unwrap();
    assert!(revised.my_assigned_buckets().len() < original.my_assigned_buckets().len());
    router.drain();
    owner.maintain().await.unwrap();
    assert!(dispatch.snapshot(Instant::now()).is_none());
}

#[test]
fn confirmed_rebalance_during_readiness_uses_only_the_published_shards() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    let (publisher, subscriber) = watch::channel(sample(now, 1, 1, vec![member("a")]));
    router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    let current = dispatch_current(
        &subscriber,
        now,
        || {
            publisher.send_replace(sample(now, 2, 2, vec![member("a"), member("b")]));
            router
                .replace_membership(&subscriber.borrow(), now)
                .unwrap();
            true
        },
        |sample, at| router.snapshot_for(at, Some(sample)),
    )
    .expect("the updated assignments were already confirmed");
    assert_eq!(current.routing_generation, 2);
    assert_eq!(current.owner_of(0).unwrap().instance_id, "a");
    let moved = (0..SHARD_BUCKET_COUNT)
        .find(|bucket| current.owner_of(*bucket).unwrap().instance_id == "b")
        .unwrap();
    assert!(current.my_assigned_buckets().binary_search(&moved).is_err());
}

#[test]
fn heartbeat_publication_progresses_while_dispatch_checks_readiness() {
    use std::sync::mpsc::sync_channel;
    let now = Instant::now();
    for (next, expected) in [
        (sample(now, 2, 1, vec![member("a")]), Some(1)),
        (
            MembershipUpdate::Unavailable {
                sequence: 2,
                routing_generation: 2,
            },
            None,
        ),
    ] {
        let (publisher, subscriber) = watch::channel(sample(now, 1, 1, vec![member("a")]));
        let _publisher_keeps_watch_open = publisher.clone();
        let member_deadline = Mutex::new(());
        let (dispatch_entered, heartbeat_waits) = sync_channel(0);
        let (heartbeat_published, dispatch_waits) = sync_channel(0);
        std::thread::scope(|scope| {
            let deadline = &member_deadline;
            let heartbeat = scope.spawn(move || {
                let _deadline = deadline.lock().unwrap();
                heartbeat_waits
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                publisher.send_replace(next);
                heartbeat_published.send(()).unwrap();
            });
            let result = dispatch_current(
                &subscriber,
                now,
                || {
                    dispatch_entered.send(()).unwrap();
                    dispatch_waits.recv_timeout(Duration::from_secs(2)).unwrap();
                    let _deadline = member_deadline.lock().unwrap();
                    true
                },
                |sample, _| Some(sample.routing_generation),
            );
            assert_eq!(result, expected);
            heartbeat.join().unwrap();
        });
    }
}

#[test]
fn last_membership_read_orders_view_selection_before_replacement() {
    use std::sync::mpsc::{sync_channel, RecvTimeoutError};

    let now = Instant::now();
    let (publisher, subscriber) = watch::channel(sample(now, 1, 1, vec![member("a")]));
    let (selecting, wait_for_selection) = sync_channel(0);
    let (publishing, wait_for_publication) = sync_channel(0);
    let (published, wait_for_replacement) = sync_channel(1);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            wait_for_selection
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
            publishing.send(()).unwrap();
            publisher.send_replace(MembershipUpdate::Unavailable {
                sequence: 2,
                routing_generation: 2,
            });
            published.send(()).unwrap();
        });
        let selected = dispatch_current(
            &subscriber,
            now,
            || true,
            |sample, _| {
                selecting.send(()).unwrap();
                wait_for_publication
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                assert_eq!(
                    wait_for_replacement.recv_timeout(Duration::from_millis(50)),
                    Err(RecvTimeoutError::Timeout),
                );
                Some(sample.routing_generation)
            },
        );
        assert_eq!(selected, Some(1));
        wait_for_replacement
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(dispatch_current(
            &subscriber,
            now,
            || true,
            |sample, _| Some(sample.routing_generation)
        )
        .is_none());
    });
}

#[test]
fn jump_matches_reference_vectors() {
    for (bucket, slots) in [
        (0, [0, 0, 0]),
        (1, [0, 0, 6]),
        (67, [0, 2, 2]),
        (294, [0, 1, 5]),
        (511, [0, 0, 3]),
        (1018, [0, 1, 1]),
        (1023, [0, 1, 4]),
    ] {
        for (members, slot) in [1, 3, 8].into_iter().zip(slots) {
            assert_eq!(shard_slot(bucket, members), Some(slot));
        }
    }
}

#[test]
fn all_1024_buckets_partition_identically_under_member_permutation() {
    let now = Instant::now();
    for member_count in [1, 3, 8] {
        let members: Vec<_> = (0..member_count)
            .map(|index| member(&format!("member-{index}")))
            .collect();
        let mut reversed = members.clone();
        reversed.reverse();
        let mut bucket_counts = [0; BUCKETS];
        for (rank, local) in members.iter().enumerate() {
            let router = ShardRouter::new(local.instance_id.clone());
            let first = router.replace_membership(&sample(now, 1, 1, members.clone()), now);
            assert!(first.unwrap().wake_local_lanes);
            let view = router.snapshot(now).unwrap();
            assert_eq!(view.is_rank_zero(), rank == 0);
            for bucket in view.my_assigned_buckets() {
                bucket_counts[usize::from(*bucket)] += 1;
                assert_eq!(view.owner_of(*bucket), Some(local));
            }
            assert_eq!(view.owner_of(SHARD_BUCKET_COUNT), None);
            let change = router
                .replace_membership(&sample(now, 2, 1, reversed.clone()), now)
                .unwrap();
            assert_eq!(change, PlacementChange::default());
            let refreshed = router.snapshot(now).unwrap();
            assert_eq!(view.my_assigned_buckets(), refreshed.my_assigned_buckets());
            assert_eq!(view.placement_revision(), refreshed.placement_revision());
        }
        assert_eq!(bucket_counts, [1; BUCKETS]);
    }
}

#[test]
fn expired_and_draining_members_own_no_buckets() {
    let now = Instant::now();
    let router = ShardRouter::new("draining".into());
    let mut expired = member("expired");
    expired.expires_at_ms = 1;
    let mut draining = member("draining");
    draining.draining = true;
    let mut live = member("live");
    live.expires_at_ms = 11;
    router
        .replace_membership(
            &sample(now, 1, 1, vec![expired, draining, live.clone()]),
            now,
        )
        .unwrap();
    let view = router.snapshot(now).unwrap();
    assert!(view.my_assigned_buckets().is_empty());
    assert!(!view.is_rank_zero());
    assert!(view.work_scope().is_none());
    assert_eq!(view.valid_until(), now + Duration::from_millis(10));
    assert!((0..SHARD_BUCKET_COUNT).all(|bucket| view.owner_of(bucket) == Some(&live)));
    assert!(router.snapshot(view.valid_until()).is_none());
    let bucket = sandbox_shard_id("sbx-fixture");
    assert!(!view.my_assigned_buckets().contains(&bucket));
}

#[test]
fn empty_membership_has_no_leader_and_invalid_publication_withdraws() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    assert!(router.snapshot(now).is_none());
    router
        .replace_membership(&sample(now, 1, 1, vec![]), now)
        .unwrap();
    let empty = router.snapshot(now).unwrap();
    assert!(empty.owner_of(0).is_none());
    assert!(!empty.is_rank_zero());
    assert!(empty.my_assigned_buckets().is_empty());

    router
        .replace_membership(&sample(now, 2, 2, vec![member("a")]), now)
        .unwrap();
    let duplicate = sample(now, 3, 3, vec![member("a"), member("a")]);
    assert!(matches!(
        router.replace_membership(&duplicate, now),
        Err(OwnershipError::Invalid(_))
    ));
    assert!(router.snapshot(now).is_none());
    assert!(matches!(
        router.replace_membership(&sample(now, 2, 2, vec![member("a")]), now),
        Err(OwnershipError::Stale)
    ));
}

#[test]
fn publication_refuses_live_protocol_mismatch_before_invalid_identity() {
    let now = Instant::now();
    let router = ShardRouter::new("local".into());
    let mut incompatible = member("");
    incompatible.protocol = PROTOCOL_VERSION + 1;
    incompatible.draining = true;
    assert_eq!(
        router.replace_membership(&sample(now, 1, 1, vec![incompatible.clone()]), now),
        Err(OwnershipError::IncompatibleProtocol),
    );
    incompatible.expires_at_ms = 1;
    assert_eq!(
        router.replace_membership(&sample(now, 2, 2, vec![incompatible]), now),
        Err(OwnershipError::Invalid(
            "invalid or duplicate membership identity".into(),
        )),
    );

    let mut full = member("local");
    full.owned_agents = full.max_owned_agents;
    router
        .replace_membership(&sample(now, 3, 3, vec![full]), now)
        .unwrap();
    let view = router.snapshot(now).unwrap();
    let scope = view.work_scope().unwrap();
    assert_eq!(scope.member_instance_id, "local");
    assert_eq!(scope.protocol, PROTOCOL_VERSION);
    assert_eq!(scope.buckets.len(), 1024);
    assert_eq!(scope.placement_revision, 1);
    assert!(view.is_rank_zero());
}

#[test]
fn duplicate_publication_preserves_view_and_drain_refuses_even_that_duplicate() {
    let now = Instant::now();
    let router = ShardRouter::new("local".into());
    let original = sample(now, 7, 3, vec![member("local")]);
    assert!(router.replace_membership(&original, now).unwrap().revised);
    let prior = router.snapshot(now).unwrap();
    assert_eq!(
        router.replace_membership(&sample(now, 7, 3, vec![member("")]), now),
        Ok(PlacementChange::default()),
    );
    assert!(Arc::ptr_eq(&router.snapshot(now).unwrap(), &prior));
    for (sequence, generation) in [(7, 4), (6, 3), (8, 2)] {
        assert_eq!(
            router.replace_membership(&sample(now, sequence, generation, vec![]), now),
            Err(OwnershipError::Stale),
        );
        assert!(Arc::ptr_eq(&router.snapshot(now).unwrap(), &prior));
    }
    router.drain();
    assert_eq!(
        router.replace_membership(&original, now),
        Err(OwnershipError::Stale),
    );
    assert!(router.snapshot(now).is_none());
}

#[test]
fn a_view_contains_exactly_its_members() {
    let now = Instant::now();
    let router = ShardRouter::new("b".into());
    let mut draining = member("c");
    draining.draining = true;
    let members = vec![member("d"), draining, member("b"), member("a")];
    router
        .replace_membership(&sample(now, 1, 1, members), now)
        .unwrap();
    let view = router.snapshot(now).unwrap();
    for (identity, expected) in [
        ("a", true),
        ("b", true),
        ("c", false),
        ("d", true),
        ("", false),
    ] {
        assert_eq!(view.contains_member(identity), expected, "{identity}");
    }
}

#[test]
fn the_preferred_member_owns_the_bucket_of_its_parent() {
    let now = Instant::now();
    let members = vec![member("c"), member("a"), member("b")];
    let router = ShardRouter::new("a".into());
    router
        .replace_membership(&sample(now, 1, 1, members.clone()), now)
        .unwrap();
    let view = router.snapshot(now).unwrap();
    let membership = Membership { now_ms: 1, members };
    for index in 0..200 {
        let parent = SandboxId(format!("sbx-preferred-{index}"));
        let preferred = preferred_member(&parent, &membership).unwrap();
        assert_eq!(preferred, view.owner_of(sandbox_shard_id(parent.as_str())));
    }
    let empty = Membership {
        now_ms: 1,
        members: Vec::new(),
    };
    assert_eq!(preferred_member(&SandboxId("sbx".into()), &empty), Ok(None));
}

#[tokio::test(start_paused = true)]
async fn the_lifecycle_scope_needs_the_published_generation() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = OwnershipCoordinator::register(store.clone(), member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let dispatch = DispatchRouting::new(owner.clone(), router.clone());
    let membership = owner.subscribe_membership();
    router
        .replace_membership(&membership.borrow(), Instant::now())
        .unwrap();
    let (view, live) = dispatch.lifecycle_scope().unwrap();
    assert!(view.is_rank_zero());
    assert_eq!(live, ["a"]);

    let _peer = OwnershipCoordinator::register(store, member("b"))
        .await
        .unwrap();
    owner.maintain().await.unwrap();
    assert!(dispatch.lifecycle_scope().is_none());
    router
        .replace_membership(&membership.borrow(), Instant::now())
        .unwrap();
    let (_, live) = dispatch.lifecycle_scope().unwrap();
    assert_eq!(live, ["a", "b"]);
    router.drain();
    assert!(dispatch.lifecycle_scope().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_refreshed_placement_is_published_at_once() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = OwnershipCoordinator::register(store.clone(), member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let dispatch = DispatchRouting::new(owner.clone(), router.clone());
    router
        .replace_membership(&owner.subscribe_membership().borrow(), Instant::now())
        .unwrap();
    let first = dispatch.snapshot(Instant::now()).unwrap();
    let _peer = OwnershipCoordinator::register(store, member("b"))
        .await
        .unwrap();
    // No router task runs here: the refresh itself has to publish the new placement.
    tokio::time::advance(Duration::from_secs(1)).await;
    let remaining = first.valid_until() - Instant::now();
    assert!(
        dispatch
            .refresh_placement_view(remaining + Duration::from_millis(1))
            .await
    );
    let refreshed = dispatch.snapshot(Instant::now()).unwrap();
    assert!(refreshed.placement_revision() > first.placement_revision());
    assert!(refreshed.my_assigned_buckets().len() < first.my_assigned_buckets().len());

    let (_, standalone) = DispatchRouting::standalone("a".into());
    assert!(!standalone.refresh_placement_view(Duration::ZERO).await);
}

fn current_candidate(view: &ShardView) -> ScopedCandidate<u64> {
    ScopedCandidate {
        id: 42,
        sandbox_id: SandboxId("sbx-e2-rebalance-0731".into()),
        shard_id: 4,
        placement_revision: view.placement_revision(),
    }
}

#[tokio::test]
async fn coalesced_topology_changes_discard_old_work_and_wake_current_scope() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    let (publisher, subscriber) = tokio::sync::watch::channel(sample(now, 1, 1, vec![member("a")]));
    router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    let first = router.snapshot(now).unwrap();
    let candidate = current_candidate(&first);
    let cursor = ScopedCursor {
        placement_revision: first.placement_revision(),
        after: candidate.id,
    };
    let scope = first.work_scope().unwrap();
    assert!(scope.accepts(&candidate));
    assert!(scope.accepts_cursor(&cursor));
    assert_eq!(shard_slot(4, 2), Some(1));

    publisher.send_replace(sample(now, 2, 2, vec![member("b"), member("a")]));
    publisher.send_replace(sample(now, 3, 3, vec![member("a")]));

    let change = router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    let last = router.snapshot(now).unwrap();
    assert_eq!(last.owner_of(4), first.owner_of(4));
    assert_eq!(last.sample_sequence(), 3);
    let scope = last.work_scope().unwrap();
    assert!(!scope.accepts(&candidate));
    assert!(!scope.accepts_cursor(&cursor));
    assert!(change.revised);
    assert!(change.wake_local_lanes);
}

#[test]
fn coalesced_withdrawal_discards_old_work_and_wakes_regained_buckets() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    let (publisher, subscriber) = tokio::sync::watch::channel(sample(now, 1, 1, vec![member("a")]));
    router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    let first = router.snapshot(now).unwrap();
    let candidate = current_candidate(&first);
    publisher.send_replace(MembershipUpdate::Unavailable {
        sequence: 2,
        routing_generation: 2,
    });
    publisher.send_replace(sample(now, 3, 3, vec![member("a")]));

    let change = router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    assert!(change.revised);
    assert!(change.wake_local_lanes);
    assert!(!router
        .snapshot(now)
        .unwrap()
        .work_scope()
        .unwrap()
        .accepts(&candidate));
}

#[test]
fn reconfirmation_after_expiry_wakes_and_invalidates_the_previous_scope() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    router
        .replace_membership(&sample(now, 1, 1, vec![member("a")]), now)
        .unwrap();
    let first = router.snapshot(now).unwrap();
    let expired_at = first.valid_until();
    assert!(router.snapshot(expired_at).is_none());
    let candidate = current_candidate(&first);

    // A paused subscriber can see only the reconfirmation, after the publisher
    // accounts for both expiry and the renewed availability.
    let change = router
        .replace_membership(&sample(expired_at, 2, 3, vec![member("a")]), expired_at)
        .unwrap();
    assert!(change.wake_local_lanes);
    let refreshed = router.snapshot(expired_at).unwrap();
    assert!(!refreshed.work_scope().unwrap().accepts(&candidate));
}

#[tokio::test(start_paused = true)]
async fn lifecycle_wake_advances_once_per_confirmed_local_generation() {
    use tokio::sync::Notify;

    let store = Arc::new(MemoryOwnershipStore::default());
    let coordinator = OwnershipCoordinator::register(store.clone(), member("a"))
        .await
        .unwrap();
    let router = Arc::new(ShardRouter::new("a".into()));
    let lifecycle = Arc::new(Notify::new());
    let (stop, shutdown) = watch::channel(false);
    let updates = tokio::spawn({
        let router = router.clone();
        let coordinator = coordinator.clone();
        let lifecycle = lifecycle.clone();
        async move {
            router
                .run_membership_updates(&coordinator, &[], Some(&lifecycle), shutdown)
                .await;
        }
    });
    tokio::time::timeout(Duration::from_millis(100), lifecycle.notified())
        .await
        .unwrap();
    let first = router.snapshot(Instant::now()).unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    coordinator.maintain().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), lifecycle.notified())
            .await
            .is_err()
    );
    let renewed = router.snapshot(Instant::now()).unwrap();
    assert_eq!(renewed.routing_generation, first.routing_generation);
    assert!(renewed.sample_sequence() > first.sample_sequence());

    let _peer = OwnershipCoordinator::register(store, member("b"))
        .await
        .unwrap();
    coordinator.maintain().await.unwrap();
    tokio::time::timeout(Duration::from_millis(100), lifecycle.notified())
        .await
        .unwrap();
    let changed = router.snapshot(Instant::now()).unwrap();
    assert!(changed.routing_generation > renewed.routing_generation);
    stop.send_replace(true);
    updates.await.unwrap();
    assert!(router.snapshot(Instant::now()).is_none());
}

#[test]
fn unchanged_identities_reuse_assignments_and_a_same_generation_change_withdraws() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    router
        .replace_membership(&sample(now, 1, 1, vec![member("a")]), now)
        .unwrap();
    let first = router.snapshot(now).unwrap();
    let mut updated = member("a");
    updated.owned_agents = 3;
    let fresh = router
        .replace_membership(&sample(now, 2, 1, vec![updated.clone()]), now)
        .unwrap();
    assert_eq!(fresh, PlacementChange::default());
    let second = router.snapshot(now).unwrap();
    assert_eq!(second.owner_of(0).unwrap().owned_agents, 3);
    assert!(Arc::ptr_eq(
        first.assignments.as_ref().unwrap(),
        second.assignments.as_ref().unwrap()
    ));

    let generation = router
        .replace_membership(&sample(now, 3, 2, vec![updated]), now)
        .unwrap();
    assert!(generation.revised);
    assert!(!generation.wake_local_lanes);
    let third = router.snapshot(now).unwrap();
    assert!(Arc::ptr_eq(
        &second.assigned_buckets,
        &third.assigned_buckets
    ));

    assert_eq!(
        router.replace_membership(&sample(now, 4, 2, vec![member("a"), member("b")]), now),
        Err(OwnershipError::Invalid(
            "routing topology changed without a new generation".into()
        ))
    );
    assert!(router.snapshot(now).is_none());
}

#[test]
fn snapshot_refresh_requires_the_same_generation_and_a_nonempty_local_assignment() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    router
        .replace_membership(&sample(now, 4, 2, vec![member("a")]), now)
        .unwrap();
    let published = router.snapshot(now).unwrap();
    for (sequence, generation) in [(3, 2), (5, 1), (5, 3)] {
        let MembershipUpdate::Confirmed(latest) =
            sample(now, sequence, generation, vec![member("a")])
        else {
            panic!("expected confirmed membership");
        };
        assert!(router.snapshot_for(now, Some(&latest)).is_none());
        assert!(Arc::ptr_eq(&published, &router.snapshot(now).unwrap()));
    }
    let MembershipUpdate::Confirmed(latest) = sample(now, 5, 2, vec![member("a")]) else {
        panic!("expected confirmed membership");
    };
    let refreshed = router.snapshot_for(now, Some(&latest)).unwrap();
    assert_eq!(refreshed.sample_sequence(), 5);
    assert_eq!(
        refreshed.placement_revision(),
        published.placement_revision()
    );
    let duplicate = router.snapshot_for(now, Some(&latest)).unwrap();
    assert!(Arc::ptr_eq(&refreshed, &duplicate));

    let outsider = ShardRouter::new("outside".into());
    outsider
        .replace_membership(&sample(now, 4, 2, vec![member("a")]), now)
        .unwrap();
    assert!(outsider
        .snapshot(now)
        .unwrap()
        .my_assigned_buckets()
        .is_empty());
    assert!(outsider.snapshot_for(now, Some(&latest)).is_none());
    assert_eq!(outsider.snapshot(now).unwrap().sample_sequence(), 4);
}

#[test]
fn coalesced_freshness_renewals_keep_cursor_and_skip_rebalance_wake() {
    let now = Instant::now();
    let router = ShardRouter::new("a".into());
    let (publisher, subscriber) = tokio::sync::watch::channel(sample(now, 1, 1, vec![member("a")]));
    router
        .replace_membership(&subscriber.borrow(), now)
        .unwrap();
    let first = router.snapshot(now).unwrap();
    let candidate = current_candidate(&first);
    let cursor = ScopedCursor {
        placement_revision: first.placement_revision(),
        after: candidate.id,
    };
    let mut full = member("a");
    full.owned_agents = full.max_owned_agents;
    publisher.send_replace(sample(now, 2, 1, vec![full.clone()]));
    let later = now + Duration::from_secs(1);
    publisher.send_replace(sample(later, 3, 1, vec![full]));

    let change = router
        .replace_membership(&subscriber.borrow(), later)
        .unwrap();
    let fresh = router.snapshot(later).unwrap();
    assert_eq!(change, PlacementChange::default());
    assert_eq!(fresh.sample_sequence(), 3);
    assert!(fresh.valid_until() > first.valid_until());
    let scope = fresh.work_scope().unwrap();
    assert!(scope.accepts(&candidate));
    assert!(scope.accepts_cursor(&cursor));
}

#[tokio::test]
async fn placement_revision_subscription_fires_on_revision_and_drain_only() {
    let now = Instant::now();
    let (router, routing) = DispatchRouting::standalone("a".into());
    router
        .replace_membership(&sample(now, 1, 1, vec![member("a")]), now)
        .unwrap();
    let mut revisions = routing.subscribe_placement_revision();
    assert_eq!(*revisions.borrow(), 1);

    // Heartbeat freshness renewal keeps the same revision and does not notify.
    let later = now + Duration::from_secs(1);
    router
        .replace_membership(&sample(later, 2, 1, vec![member("a")]), later)
        .unwrap();
    assert!(!revisions.has_changed().unwrap());

    // A new routing generation bumps placement_revision and notifies watchers.
    router
        .replace_membership(&sample(later, 3, 2, vec![member("a")]), later)
        .unwrap();
    revisions.changed().await.unwrap();
    assert_eq!(*revisions.borrow(), 2);

    // Draining withdraws placement and notifies watchers immediately.
    router.drain();
    revisions.changed().await.unwrap();
    assert_eq!(*revisions.borrow(), 3);
}
