use std::time::Duration;

use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, PROTOCOL_VERSION};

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

impl DispatchRouting {
    pub(crate) fn fixture() -> Self {
        let now = Instant::now();
        let duration = Duration::from_secs(3_600);
        let mut local = member("fixture-member");
        local.expires_at_ms = duration.as_millis() as i64;
        let (router, dispatch) = Self::standalone(local.instance_id.clone());
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: 0,
                        members: vec![local],
                    },
                    sample_started_at: now,
                    valid_until: now + duration,
                }),
                now,
            )
            .unwrap();
        dispatch
    }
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

#[tokio::test(start_paused = true)]
async fn standalone_scheduler_handles_see_reconfirmation_and_synchronous_drain() {
    let (router, dispatch) = DispatchRouting::standalone("local".into());
    let held = dispatch.clone();
    assert!(held.snapshot(Instant::now()).is_none());
    let started = Instant::now();
    router
        .replace_membership(&sample(started, 1, 1, vec![member("local")]), started)
        .unwrap();
    let initial = held.snapshot(started).unwrap();
    assert_eq!(initial.my_assigned_buckets().len(), BUCKETS);

    tokio::time::advance(Duration::from_secs(8)).await;
    let renewed = Instant::now();
    assert!(held.snapshot(renewed).is_none());
    let change = router
        .replace_membership(&sample(renewed, 2, 1, vec![member("local")]), renewed)
        .unwrap();
    assert!(change.wake_local_lanes);
    let restored = held.snapshot(renewed).unwrap();
    assert_eq!(restored.my_assigned_buckets().len(), BUCKETS);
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
            let result = dispatch_generation(&subscriber, now, || {
                dispatch_entered.send(()).unwrap();
                dispatch_waits.recv_timeout(Duration::from_secs(2)).unwrap();
                let _deadline = member_deadline.lock().unwrap();
                true
            });
            assert_eq!(result.map(|(generation, _)| generation), expected);
            heartbeat.join().unwrap();
        });
    }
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
            assert_eq!(jump_bucket(bucket, members), slot);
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
    assert!(!router.is_local(&SandboxId("sbx-fixture".into()), now));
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
    assert_eq!(jump_bucket(4, 2), 1);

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

mod mongo {
    use super::*;
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::{
        agent_ownership::{AgentPlacementTarget, OwnershipStore},
        AgentId,
    };
    use mongodb::bson::{doc, Bson, Document};
    use mongodb::Client;

    #[tokio::test]
    #[ignore = "requires the disposable Mongo replica-set runner"]
    async fn same_parent_agents_use_one_placement_for_acquisition_and_retry() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
        let name = format!("cma_e2_placement_{}", uuid::Uuid::new_v4().simple());
        let client = Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&name);
        database.create_collection("agents").await.unwrap();
        let store = MongoAgentOwnership::open(&client, &name).await.unwrap();
        store.register(member("a")).await.unwrap();
        let mut assigned = member("b");
        assigned.max_owned_agents = 2;
        store.register(assigned).await.unwrap();
        let parent = SandboxId("sbx-e2-rebalance-0731".into());
        let shard = sandbox_shard_id(parent.as_str());
        assert_eq!(shard, 4);
        let agents = database.collection::<Document>("agents");
        let mut incumbents = Vec::new();
        for (id, bucket) in [
            ("agt_e2_first", Bson::Int32(i32::from(shard))),
            ("agt_e2_second", Bson::Int64(i64::from(shard))),
            ("agt_e2_waiting", Bson::Int32(i32::from(shard))),
        ] {
            let lineage = doc! {
                "sandbox_id": parent.as_str(),
                "record": {"sandbox_id": parent.as_str()},
                "shard_id": bucket,
            };
            let mut record = lineage.clone();
            record.insert("_id", id);
            agents.insert_one(record).await.unwrap();
            let target = AgentPlacementTarget {
                agent_id: AgentId(id.into()),
                sandbox_id: parent.clone(),
            };
            for malformed in [
                doc! {"sandbox_id": [parent.as_str()]},
                doc! {"record.sandbox_id": [parent.as_str()]},
                doc! {"shard_id": [i32::from(shard)]},
                doc! {"shard_id": f64::from(shard)},
            ] {
                agents
                    .update_one(doc! {"_id": id}, doc! {"$set": malformed})
                    .await
                    .unwrap();
                assert_eq!(
                    store.acquire_target(&target, "b").await,
                    Err(OwnershipError::Stale)
                );
                assert!(store.owner(&target.agent_id).await.unwrap().is_none());
                agents
                    .update_one(doc! {"_id": id}, doc! {"$set": &lineage})
                    .await
                    .unwrap();
            }
            assert!(store.acquire_target(&target, "a").await.unwrap().is_none());
            if id == "agt_e2_waiting" {
                assert!(store.acquire_target(&target, "b").await.unwrap().is_none());
                assert!(store.owner(&target.agent_id).await.unwrap().is_none());
                continue;
            }
            let first = store.acquire_target(&target, "b").await.unwrap().unwrap();
            assert_eq!(first.token.instance_id, "b");
            let repeated = store.acquire_target(&target, "b").await.unwrap().unwrap();
            assert_eq!(repeated.token, first.token);
            let wrong = AgentPlacementTarget {
                sandbox_id: SandboxId("sbx-e2-16".into()),
                ..target.clone()
            };
            assert_eq!(
                store.acquire_target(&wrong, "b").await,
                Err(OwnershipError::Stale)
            );
            assert_eq!(
                store.owner(&target.agent_id).await.unwrap().unwrap().token,
                first.token
            );
            store.release(&first.token).await.unwrap();
            let next = store.acquire_target(&target, "b").await.unwrap().unwrap();
            assert_eq!(next.token.epoch, first.token.epoch + 1);
            assert_eq!(next.token.instance_id, "b");
            incumbents.push((target, next.token));
        }
        for (target, token) in incumbents {
            let at_capacity = store.acquire_target(&target, "b").await.unwrap().unwrap();
            assert_eq!(at_capacity.token, token);
        }
        let mut counts: Vec<_> = store
            .membership()
            .await
            .unwrap()
            .members
            .into_iter()
            .map(|member| (member.instance_id, member.owned_agents))
            .collect();
        counts.sort_unstable();
        assert_eq!(counts, [("a".into(), 0), ("b".into(), 2)]);
        database.drop().await.unwrap();
    }
}
