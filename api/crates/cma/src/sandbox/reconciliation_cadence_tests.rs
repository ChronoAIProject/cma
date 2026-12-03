use super::*;
use crate::background::{BackgroundBudget, BackgroundWork};
use std::sync::Arc;
use tokio::sync::{watch, Notify};

async fn settle() {
    for _ in 0..40 {
        tokio::task::yield_now().await;
    }
}

fn work(budget: Arc<BackgroundBudget>) -> BackgroundWork {
    BackgroundWork::new(
        budget,
        "sandbox_reconciliation",
        Duration::from_secs(30),
        Duration::from_secs(15),
    )
}

fn spawn(reconciler: SandboxReconciler) -> (watch::Sender<bool>, tokio::task::JoinHandle<()>) {
    let (stop, signal) = watch::channel(false);
    let activity = crate::worker_supervision::Workers::new().get("sandbox_reconciliation");
    (stop, reconciler.spawn_supervised(signal, activity))
}

#[tokio::test(start_paused = true)]
async fn startup_pass_under_contention_returns_its_slot_and_later_passes_share_the_budget() {
    let (store, reconciler) = setup(1, Duration::ZERO).await;
    let shared = BackgroundBudget::new();
    let work = work(shared.clone());
    let reconciler = reconciler
        .with_background_work(work.clone())
        .reserve_startup_attempt()
        .unwrap();
    let optional = BackgroundWork::new(
        shared.clone(),
        "fixture_optional",
        Duration::from_secs(60),
        Duration::ZERO,
    );
    let release = Arc::new(Notify::new());
    let released = release.clone();
    let occupied = tokio::spawn(async move {
        optional
            .run(|| async {
                released.notified().await;
                Ok(())
            })
            .await
    });
    settle().await;
    let foreground = shared.foreground();
    let (stop, scheduler) = spawn(reconciler);
    settle().await;
    assert_eq!(store.keys("authority"), ["start"]);

    drop(foreground);
    let capacity_probe = BackgroundWork::new(
        shared.clone(),
        "fixture_capacity_probe",
        Duration::from_secs(1),
        Duration::ZERO,
    );
    assert_eq!(
        capacity_probe.run(|| async { Ok(()) }).await.unwrap(),
        Some(())
    );

    let _foreground = shared.foreground();
    tokio::time::advance(Duration::from_secs(15)).await;
    settle().await;
    assert_eq!(store.keys("authority"), ["start"]);
    assert!(work.next_run_at() > Instant::now());
    release.notify_one();
    assert_eq!(occupied.await.unwrap().unwrap(), Some(()));
    stop.send(true).unwrap();
    scheduler.await.unwrap();
}

fn publish_startup_placement(router: &crate::agent_manager::shard_router::ShardRouter) {
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    };

    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: "fixture".into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "https://example.invalid".into(),
                        expires_at_ms: 30_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 8,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(30),
            }),
            now,
        )
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn startup_pass_waits_for_placement_under_shared_contention() {
    use crate::agent_manager::shard_router::DispatchRouting;

    let (_, mut reconciler) = setup(1, Duration::ZERO).await;
    let (router, routing) = DispatchRouting::standalone("fixture".into());
    reconciler.routing = Some(routing);
    let shared = BackgroundBudget::new();
    let work = work(shared.clone());
    let reconciler = reconciler
        .with_background_work(work.clone())
        .reserve_startup_attempt()
        .unwrap();
    let optional = BackgroundWork::new(
        shared.clone(),
        "fixture_optional",
        Duration::from_secs(60),
        Duration::ZERO,
    );
    let occupied =
        tokio::spawn(async move { optional.run(std::future::pending::<Result<(), _>>).await });
    settle().await;
    let _foreground = shared.foreground();
    let (stop, scheduler) = spawn(reconciler);
    settle().await;
    assert_eq!(work.next_run_at(), Instant::now());

    publish_startup_placement(&router);
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    // The in-memory fixture has no binding publisher. The admitted pass reaches
    // that error and schedules the failure backoff, which exceeds the busy retry.
    assert!(work.next_run_at() >= Instant::now() + Duration::from_millis(1500));
    stop.send(true).unwrap();
    scheduler.await.unwrap();
    occupied.abort();
    assert!(occupied.await.unwrap_err().is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn expired_startup_placement_cannot_renew_the_global_claim() {
    use crate::agent_manager::shard_router::DispatchRouting;

    let (store, mut reconciler) = setup(1, Duration::ZERO).await;
    let (router, routing) = DispatchRouting::standalone("fixture".into());
    reconciler.routing = Some(routing);
    publish_startup_placement(&router);
    let startup_placement = reconciler.current_placement().unwrap();
    router.drain();

    let (_stop, signal) = watch::channel(false);
    let _ = reconciler
        .run_due_supervised(SystemTime::now(), &signal, Some(startup_placement))
        .await
        .unwrap();
    assert!(store.keys("global_claim").is_empty());
}

#[tokio::test(start_paused = true)]
async fn late_startup_placement_queues_once_on_the_shared_semaphore() {
    let (store, mut reconciler) = setup(1, Duration::ZERO).await;
    let (router, routing) =
        crate::agent_manager::shard_router::DispatchRouting::standalone("fixture".into());
    reconciler.routing = Some(routing);
    let shared = BackgroundBudget::new();
    let work = work(shared.clone());
    let (stop, scheduler) = spawn(
        reconciler
            .with_background_work(work.clone())
            .reserve_startup_attempt()
            .unwrap(),
    );
    settle().await;
    assert!(store.keys("authority").is_empty());
    assert!(
        shared.reserve(1).is_none(),
        "waiting for eligible placement"
    );

    tokio::time::advance(Duration::from_secs(11)).await;
    settle().await;
    assert!(store.keys("authority").is_empty());
    assert!(shared.reserve(1).is_some(), "startup slot must be returned");

    let mut occupied = Vec::new();
    for _ in 0..2 {
        let (release, held) = tokio::sync::oneshot::channel();
        let optional = BackgroundWork::new(
            shared.clone(),
            "fixture_optional",
            Duration::from_secs(60),
            Duration::ZERO,
        );
        let attempt = tokio::spawn(async move {
            optional
                .run(|| async {
                    held.await.unwrap();
                    Ok(())
                })
                .await
        });
        occupied.push((release, attempt));
    }
    settle().await;
    let _foreground = shared.foreground();
    publish_startup_placement(&router);
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
        assert!(store.keys("global_claim").is_empty(), "both slots are held");
    }
    let (release, attempt) = occupied.pop().unwrap();
    release.send(()).unwrap();
    assert_eq!(attempt.await.unwrap().unwrap(), Some(()));
    settle().await;
    assert_eq!(store.keys("global_claim"), ["fixture"]);

    tokio::time::advance(Duration::from_secs(15)).await;
    settle().await;
    assert_eq!(store.keys("global_claim"), ["fixture"]);
    assert!(
        work.next_run_at() > Instant::now(),
        "ordinary pass was deferred"
    );
    let (release, attempt) = occupied.pop().unwrap();
    release.send(()).unwrap();
    assert_eq!(attempt.await.unwrap().unwrap(), Some(()));
    stop.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn budget_denial_resumes_at_work_deadline_while_disabled_mode_keeps_its_tick() {
    for enabled in [false, true] {
        let shared = BackgroundBudget::new();
        let _foreground = shared.foreground();
        let optional = BackgroundWork::new(
            shared.clone(),
            "fixture_optional",
            Duration::from_secs(60),
            Duration::ZERO,
        );
        let release = Arc::new(Notify::new());
        let released = release.clone();
        let occupied = tokio::spawn(async move {
            optional
                .run(|| async {
                    released.notified().await;
                    Ok(())
                })
                .await
        });
        settle().await;
        let (store, reconciler) = setup(1, Duration::ZERO).await;
        let work = work(shared);
        let (stop, scheduler) = spawn(
            reconciler
                .with_background_work(work.clone())
                .with_background_resumption(enabled),
        );
        settle().await;
        assert!(store.keys("authority").is_empty());
        let retry = work.next_run_at();
        assert!((Duration::from_millis(187)..=Duration::from_millis(250))
            .contains(&retry.duration_since(Instant::now())));
        release.notify_one();
        occupied.await.unwrap().unwrap();
        tokio::time::advance(retry.duration_since(Instant::now())).await;
        settle().await;
        if enabled {
            assert_eq!(store.keys("authority"), ["start"]);
        } else {
            assert!(store.keys("authority").is_empty());
            tokio::time::advance(Duration::from_secs(15)).await;
            settle().await;
            assert_eq!(store.keys("authority"), ["start"]);
        }
        stop.send(true).unwrap();
        scheduler.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn failures_keep_backoff_and_completion_keeps_the_jittered_fifteen_second_interval() {
    let (store, reconciler) = setup(1, Duration::ZERO).await;
    store.fail("authority", "start", Failure::Unavailable);
    let work = work(BackgroundBudget::new());
    let (stop, scheduler) = spawn(
        reconciler
            .with_background_work(work.clone())
            .with_background_resumption(true),
    );
    settle().await;
    assert_eq!(store.keys("authority"), ["start"]);
    let retry = work.next_run_at();
    assert!((Duration::from_millis(1500)..=Duration::from_secs(2))
        .contains(&retry.duration_since(Instant::now())));
    tokio::time::advance(retry.duration_since(Instant::now()) - Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(store.keys("authority").len(), 1);
    tokio::time::advance(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(store.keys("authority").len(), 2);
    let completed = work.next_run_at();
    assert!((Duration::from_millis(11250)..=Duration::from_secs(15))
        .contains(&completed.duration_since(Instant::now())));
    tokio::time::advance(completed.duration_since(Instant::now()) - Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(store.keys("authority").len(), 2);
    tokio::time::advance(Duration::from_millis(1)).await;
    settle().await;
    assert_eq!(store.keys("authority").len(), 3);
    let stopped = Instant::now();
    stop.send(true).unwrap();
    scheduler.await.unwrap();
    assert_eq!(Instant::now(), stopped, "shutdown interrupts the idle wait");
}

#[tokio::test(start_paused = true)]
async fn yielded_sweep_resumes_without_an_extra_fifteen_second_tick() {
    let (store, reconciler) = setup(8, Duration::from_secs(2)).await;
    let work = work(BackgroundBudget::new());
    let (stop, scheduler) = spawn(
        reconciler
            .with_background_work(work.clone())
            .with_background_resumption(true),
    );
    settle().await;
    for _ in 0..30 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
        if work.next_run_at() > Instant::now() {
            break;
        }
    }
    let retry = work.next_run_at();
    assert!((Duration::from_millis(187)..=Duration::from_millis(250))
        .contains(&retry.saturating_duration_since(Instant::now())));
    let before = store.keys("get").len();
    assert!(before > 0 && before < 8);
    tokio::time::advance(retry.duration_since(Instant::now())).await;
    settle().await;
    assert!(store.keys("get").len() > before);
    stop.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn reserved_driver_keeps_one_owned_attempt_and_drains_it_on_shutdown() {
    let (store, reconciler) = setup(8, Duration::from_secs(2)).await;
    let shared = BackgroundBudget::new();
    let work = work(shared.reserve(1).unwrap());
    let (stop, scheduler) = spawn(
        reconciler
            .with_background_work(work)
            .with_background_resumption(true),
    );
    settle().await;
    for _ in 0..7 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
        assert_eq!(
            store
                .keys("authority")
                .iter()
                .filter(|key| *key == "start")
                .count(),
            1
        );
    }
    let stopping = Instant::now();
    stop.send(true).unwrap();
    settle().await;
    assert!(!scheduler.is_finished());
    scheduler.await.unwrap();
    assert!(Instant::now() > stopping);
    assert_eq!(
        store.keys("authority"),
        ["start", "sbx_001", "sbx_003", "sbx_005"]
    );
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_owned_pages() {
    use super::fixtures::mongo::*;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::SandboxReconciliationStore;
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::doc;

    let (db, store, queries) = traced_mongo().await;
    let mut ids = Vec::new();
    for index in 0..6 {
        ids.push(insert(&db, &store, index).await);
    }
    let mut buckets: Vec<_> = [1, 3, 5].map(|i| sandbox_shard_id(ids[i].as_str())).into();
    buckets.sort_unstable();
    for index in [0, 2, 4] {
        assert!(buckets
            .binary_search(&sandbox_shard_id(ids[index].as_str()))
            .is_err());
    }
    let initial = WorkScope {
        member_instance_id: "fixture-member",
        protocol: PROTOCOL_VERSION,
        placement_revision: 7,
        buckets: &buckets,
    };
    let first = ScopedCursor {
        placement_revision: 7,
        after: PageRequest::new(2, None).unwrap(),
    };
    queries.lock().unwrap().clear();
    let page = store
        .sandbox_runtime_authority_in(&initial, &first)
        .await
        .unwrap();
    assert_eq!(
        page.items.iter().map(|row| &row.id).collect::<Vec<_>>(),
        [&ids[1], &ids[3]]
    );
    assert_eq!(page.next.as_deref(), Some(ids[3].as_str()));
    let onward = ScopedCursor {
        placement_revision: 7,
        after: PageRequest::new(2, page.next).unwrap(),
    };
    let tail = store
        .sandbox_runtime_authority_in(&initial, &onward)
        .await
        .unwrap();
    assert_eq!(
        tail.items.into_iter().map(|row| row.id).collect::<Vec<_>>(),
        [ids[5].clone()]
    );
    assert!(tail.next.is_none());
    {
        let trace = queries.lock().unwrap();
        assert_eq!(trace.len(), 2);
        for query in trace.iter() {
            let filter = query.get_document("filter").unwrap();
            assert_eq!(filter.keys().next().unwrap(), "shard_id");
            let expected: Vec<_> = buckets.iter().copied().map(i32::from).collect();
            assert_eq!(
                filter.get_document("shard_id").unwrap(),
                &doc! {"$in": expected}
            );
            assert_eq!(query.get_document("sort").unwrap(), &doc! {"_id": 1});
        }
        assert_eq!(
            trace[1]
                .get_document("filter")
                .unwrap()
                .get_document("_id")
                .unwrap(),
            &doc! {"$gt": ids[3].as_str()}
        );
    }
    let new_buckets = [sandbox_shard_id(ids[0].as_str())];
    let next = WorkScope {
        placement_revision: 8,
        buckets: &new_buckets,
        ..initial
    };
    assert_eq!(
        store.sandbox_runtime_authority_in(&next, &onward).await,
        Err(SandboxStoreError::Conflict)
    );
    let restart = ScopedCursor {
        placement_revision: 8,
        ..first
    };
    let fresh = store
        .sandbox_runtime_authority_in(&next, &restart)
        .await
        .unwrap();
    assert_eq!(
        fresh
            .items
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [ids[0].clone()]
    );
    assert!(fresh.next.is_none());
    db.drop().await.unwrap();
}

#[test]
fn successor_discards_incomplete_global_custody() {
    use layer2_core::sandbox::store::Page;

    let retained = sandbox(1);
    let mut sweep = Sweep {
        phase: Phase::OrphanAuthority,
        ..Sweep::default()
    };
    assert!(!sweep
        .authority
        .accept(Page {
            items: vec![retained.clone()],
            next: Some(retained.id.to_string()),
        })
        .unwrap());
    assert_eq!(
        sweep.authority.request.cursor.as_deref(),
        Some(retained.id.as_str())
    );
    sweep.reset_orphan_inventory(true);
    assert_eq!(sweep.phase, Phase::OrphanInventory);
    assert!(sweep.authority.items.is_empty());
    assert!(sweep.authority.request.cursor.is_none());
    assert!(sweep.orphan_custody.is_none());

    sweep.phase = Phase::OrphanAuthority;
    sweep.reset_orphan_inventory(false);
    assert_eq!(sweep.phase, Phase::PlatformSpend);
}

pub(in crate::sandbox::reconciliation::sweep) async fn two_replicas(
    db: &mongodb::Database,
) -> (
    crate::agent_manager::shard_router::DispatchRouting,
    crate::agent_manager::shard_router::DispatchRouting,
) {
    use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
    use tokio::time::Instant;

    let persisted = Arc::new(
        MongoAgentOwnership::open(db.client(), db.name())
            .await
            .unwrap(),
    );
    let member = |instance_id: &str| Member {
        instance_id: instance_id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "https://example.invalid".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 8,
    };
    let follower = OwnershipCoordinator::register(persisted.clone(), member("fixture-b"))
        .await
        .unwrap();
    let leader = OwnershipCoordinator::register(persisted, member("fixture-a"))
        .await
        .unwrap();
    follower.maintain().await.unwrap();
    let route = |coordinator: Arc<OwnershipCoordinator>| {
        let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
        let confirmed = coordinator.subscribe_membership().borrow().clone();
        router
            .replace_membership(&confirmed, Instant::now())
            .unwrap();
        DispatchRouting::new(coordinator, router)
    };
    (route(leader), route(follower))
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_foreign_runtime_alias() {
    use super::fixtures::mongo::{contains_runtime, finish, reconciler, traced_mongo};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{SandboxCheckpointRef, SandboxStatus};
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::{doc, Document};

    let (db, store, _) = traced_mongo().await;
    let (leader_routing, follower_routing) = two_replicas(&db).await;
    let leader_view = leader_routing.snapshot(Instant::now()).unwrap();
    let follower_view = follower_routing.snapshot(Instant::now()).unwrap();
    assert!(leader_view.is_rank_zero());
    assert!(!follower_view.is_rank_zero());
    let index = (0..128)
        .find(|index| {
            let id = sandbox(*index).id;
            follower_view
                .my_assigned_buckets()
                .binary_search(&sandbox_shard_id(id.as_str()))
                .is_ok()
        })
        .expect("fixture needs a foreign Sandbox shard");
    let mut owner = super::policy_tests::active(index, false);
    // This case covers runtime aliases only; keep the row without a Home.
    owner.lifecycle.home = None;
    owner.runtime.as_mut().unwrap().boot_id = None;
    let shard = sandbox_shard_id(owner.id.as_str());
    assert!(leader_view
        .my_assigned_buckets()
        .binary_search(&shard)
        .is_err());

    let store = Arc::new(store);
    let (leader, alias) = reconciler(store.clone(), leader_routing, true).await;
    let control = leader
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: "sbx_true_orphan".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    owner.runtime.as_mut().unwrap().runtime_id = alias.as_str().into();
    store.create_sandbox(owner.clone()).await.unwrap();
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": owner.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();

    let follower = SandboxReconciler::new(
        store.clone(),
        leader.adapter.clone(),
        leader.policy.clone(),
        "test".into(),
    )
    .with_dispatch_routing(follower_routing, store.clone(), true);
    let advertised = leader
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.handle == alias)
        .unwrap();
    assert_ne!(advertised.sandbox_id, owner.id.as_str());
    drop(
        follower
            .binding_holds
            .begin(&owner, std::slice::from_ref(&advertised))
            .unwrap(),
    );
    assert!(follower.binding_holds.protects_runtime(&advertised));
    assert!(!leader.binding_holds.protects_runtime(&advertised));

    let mut settled = super::policy_tests::active(index + 128, false);
    settled.status = SandboxStatus::Paused;
    settled.runtime = None;
    settled.lifecycle.home = None;
    settled.lifecycle.checkpoints.latest = Some(
        SandboxCheckpointRef::seal(
            &layer3_adapter::CheckpointReceipt {
                epoch: 1,
                object_reference: "fixture-paused-checkpoint".into(),
                sha256: "a".repeat(64),
                writers: layer3_adapter::WriterState::Held,
            },
            &[],
            settled.updated_at.clone(),
        )
        .unwrap(),
    );
    settled.work.settle(settled.updated_at.clone());
    let stale = leader
        .adapter
        .provision(&SandboxSpec {
            sandbox_id: settled.id.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let stale_observation = leader
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.handle == stale)
        .unwrap();
    assert_eq!(stale_observation.sandbox_id, settled.id.as_str());
    assert_eq!(
        stale_observation.generation,
        settled.lifecycle.runtime_generation_high_water
    );
    store.create_sandbox(settled.clone()).await.unwrap();
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": settled.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(sandbox_shard_id(settled.id.as_str()))}},
        )
        .await
        .unwrap();

    finish(&leader).await;
    assert!(contains_runtime(&leader, &alias).await);
    assert!(!contains_runtime(&leader, &control).await);
    assert!(!contains_runtime(&leader, &stale).await);
    assert_eq!(store.get_sandbox(&owner.id).await.unwrap(), Some(owner));
    assert_eq!(store.get_sandbox(&settled.id).await.unwrap(), Some(settled));
    db.drop().await.unwrap();
}
