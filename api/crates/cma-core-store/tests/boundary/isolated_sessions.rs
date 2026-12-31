use cma_core_store::transaction_terminal::{
    isolated_pool::IsolatedClientPool,
    quarantine_metrics::{QuarantineMetrics, RetainedSession},
};
use mongodb::{options::ClientOptions, Client};
use std::sync::{atomic::Ordering, Arc};

async fn options() -> ClientOptions {
    let address = "mongodb://127.0.0.1:1/own";
    ClientOptions::parse(address).await.unwrap()
}

#[tokio::test]
async fn only_a_pool_with_its_own_factory_uses_isolated_clients() {
    let client = Client::with_options(options().await).unwrap();
    assert!(!IsolatedClientPool::fallback(client).uses_isolated_clients());
    assert!(IsolatedClientPool::from_options(options().await).uses_isolated_clients());
}

#[tokio::test]
async fn a_borrowed_epoch_lends_its_client_and_is_never_retired() {
    let pool = IsolatedClientPool::fallback(Client::with_options(options().await).unwrap());
    pool.track_retired_clients();
    let epoch = pool.checkout().unwrap();
    let session = epoch.client().start_session().await.unwrap();
    assert!(!epoch.owns_client());
    assert!(!pool.retire_epoch(&epoch));
    epoch.stash_retired_session(session);
    let database = epoch.client().default_database().unwrap();
    assert_eq!(database.name(), "own");
    assert_eq!(pool.checkout().unwrap().epoch(), 1);
    assert_eq!(pool.retired_clients(), Some(0));
}

#[tokio::test]
async fn a_retired_owned_client_is_counted_once_after_tracking_starts() {
    let pool = IsolatedClientPool::from_options(options().await);
    assert_eq!(pool.retired_clients(), None);
    pool.track_retired_clients();
    let first = pool.checkout().unwrap();
    assert_eq!(pool.retired_clients(), Some(0));
    assert!(pool.retire_epoch(&first));
    assert_eq!(pool.retired_clients(), Some(0));
    drop(first);
    assert_eq!(pool.retired_clients(), Some(1));
    pool.track_retired_clients();
    assert_eq!(pool.retired_clients(), Some(1));
}

#[tokio::test]
async fn a_retained_session_is_counted_until_its_guard_is_dropped() {
    let client = Client::with_options(options().await).unwrap();
    let ordinary = Arc::new(QuarantineMetrics::default());
    let session = client.start_session().await.unwrap();
    drop(RetainedSession::new(session, Arc::clone(&ordinary)));
    assert_eq!(ordinary.peak_retained_sessions(), None);

    let tracked = Arc::new(QuarantineMetrics::tracking_peaks());
    let active = || tracked.active_retained_sessions.load(Ordering::SeqCst);
    assert_eq!(tracked.peak_retained_sessions(), Some(0));
    let session = client.start_session().await.unwrap();
    let id = session.id().clone();
    let mut first = RetainedSession::new(session, Arc::clone(&tracked));
    let second = client.start_session().await.unwrap();
    let second = RetainedSession::new(second, Arc::clone(&tracked));
    assert_eq!(active(), 2);
    drop(second);
    assert_eq!(active(), 1);
    assert_eq!(first.take_session().unwrap().id(), &id);
    assert!(first.take_session().is_none());
    assert_eq!(active(), 1);
    drop(first);
    assert_eq!(active(), 0);
    assert_eq!(tracked.peak_retained_sessions(), Some(2));
    assert_eq!(tracked.peak_cleanup_tasks(), Some(0));
}
