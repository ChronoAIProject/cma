use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex as StdMutex,
};
use tokio::sync::Notify;

fn sample_head(id: &str) -> Head {
    let mut head = Head::empty(id.into(), "deployment".into(), "owner".into());
    head.queue.push_back(format!("work-{id}"));
    head
}

#[tokio::test(start_paused = true)]
async fn epoch_increment_bypasses_snapshot_ttl_and_observes_fresh_work() {
    let cache: Cache = Default::default();
    let epoch = AtomicU64::new(0);
    let backing = Arc::new(StdMutex::new(BTreeMap::<String, Head>::new()));
    let fetches = Arc::new(AtomicUsize::new(0));

    let fetch = || {
        let backing = Arc::clone(&backing);
        let fetches = Arc::clone(&fetches);
        async move {
            fetches.fetch_add(1, Ordering::SeqCst);
            Ok((backing.lock().unwrap().clone(), BTreeSet::new()))
        }
    };

    // Initial load populates the cache with empty frontier.
    let (heads, _) = load_snapshot(&cache, &epoch, fetch).await.unwrap();
    assert!(heads.is_empty());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // Within the 100ms TTL and with unchanged epoch, cache is reused.
    tokio::time::advance(Duration::from_millis(10)).await;
    let (heads, _) = load_snapshot(&cache, &epoch, fetch).await.unwrap();
    assert!(heads.is_empty());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // Local enqueue commits and calls notify_discovery() -> increments snapshot_epoch.
    backing
        .lock()
        .unwrap()
        .insert("p-fresh".into(), sample_head("p-fresh"));
    epoch.fetch_add(1, Ordering::Release);

    // Immediate post-wake active_snapshot() (0ms later, still within 100ms TTL)
    // bypasses the cache and observes the newly enqueued work.
    let (heads, _) = load_snapshot(&cache, &epoch, fetch).await.unwrap();
    assert!(heads.contains_key("p-fresh"));
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn concurrent_commit_during_in_flight_read_invalidates_stale_snapshot() {
    let cache: Cache = Default::default();
    let epoch = Arc::new(AtomicU64::new(0));
    let backing = Arc::new(StdMutex::new(BTreeMap::<String, Head>::new()));
    let fetches = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let reader = {
        let cache = Arc::clone(&cache);
        let epoch = Arc::clone(&epoch);
        let backing = Arc::clone(&backing);
        let fetches = Arc::clone(&fetches);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        tokio::spawn(async move {
            load_snapshot(&cache, &epoch, || async move {
                fetches.fetch_add(1, Ordering::SeqCst);
                let stale = backing.lock().unwrap().clone();
                started.notify_one();
                release.notified().await;
                Ok((stale, BTreeSet::new()))
            })
            .await
            .unwrap()
        })
    };

    // Wait until the first fetch has captured the pre-commit state and is in flight.
    started.notified().await;

    // Concurrent local write commits and bumps epoch while the first read is in flight.
    backing
        .lock()
        .unwrap()
        .insert("p-concurrent".into(), sample_head("p-concurrent"));
    epoch.fetch_add(1, Ordering::Release);

    // Finish the stale read; it must stamp the pre-read epoch (0), not the new epoch (1).
    release.notify_one();
    let (stale_heads, _) = reader.await.unwrap();
    assert!(stale_heads.is_empty());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // Immediate next read (0ms elapsed) must NOT reuse the stale snapshot.
    let (fresh_heads, _) = load_snapshot(&cache, &epoch, || {
        let backing = Arc::clone(&backing);
        let fetches = Arc::clone(&fetches);
        async move {
            fetches.fetch_add(1, Ordering::SeqCst);
            Ok((backing.lock().unwrap().clone(), BTreeSet::new()))
        }
    })
    .await
    .unwrap();
    assert!(fresh_heads.contains_key("p-concurrent"));
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn ttl_expiry_refreshes_snapshot_for_cross_replica_work() {
    let cache: Cache = Default::default();
    let epoch = AtomicU64::new(0);
    let backing = Arc::new(StdMutex::new(BTreeMap::<String, Head>::new()));
    let fetches = Arc::new(AtomicUsize::new(0));

    let fetch = || {
        let backing = Arc::clone(&backing);
        let fetches = Arc::clone(&fetches);
        async move {
            fetches.fetch_add(1, Ordering::SeqCst);
            Ok((backing.lock().unwrap().clone(), BTreeSet::new()))
        }
    };

    let (heads, _) = load_snapshot(&cache, &epoch, fetch).await.unwrap();
    assert!(heads.is_empty());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // Another replica writes without touching this replica's local epoch.
    backing
        .lock()
        .unwrap()
        .insert("p-remote".into(), sample_head("p-remote"));
    tokio::time::advance(SNAPSHOT_TTL).await;

    let (heads, _) = load_snapshot(&cache, &epoch, fetch).await.unwrap();
    assert!(heads.contains_key("p-remote"));
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}
