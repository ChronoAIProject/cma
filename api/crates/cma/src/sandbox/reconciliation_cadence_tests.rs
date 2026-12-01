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
