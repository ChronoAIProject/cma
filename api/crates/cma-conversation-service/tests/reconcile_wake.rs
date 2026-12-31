use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use cma_conversation_service::reconcile_wake::{complete, enqueue, QueueResult, ReconcileLimits};
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn an_unattempted_reconcile_releases_the_exact_key_without_a_cooldown() {
    let key = ("owner".to_string(), 3);
    let other_key = ("owner".to_string(), 7);
    let mut pending = BTreeSet::from([key.clone(), other_key.clone()]);
    let mut recent = BTreeMap::new();
    complete(
        &mut pending,
        &mut recent,
        &key,
        false,
        Duration::from_millis(100),
    );
    assert_eq!(pending, BTreeSet::from([other_key]));
    assert!(recent.is_empty());
    assert_eq!(
        enqueue(
            &mut pending,
            &mut recent,
            &key,
            Instant::now(),
            ReconcileLimits {
                pending: 128,
                tracked: 512,
                per_peer: 16
            },
        ),
        QueueResult::Queued
    );
}

#[tokio::test(start_paused = true)]
async fn an_attempted_reconcile_coalesces_until_the_exact_cooldown_expires() {
    let key = ("owner".to_string(), 3);
    let mut pending = BTreeSet::from([key.clone()]);
    let mut recent = BTreeMap::new();
    let before = Instant::now();
    let interval = Duration::from_millis(100);
    complete(&mut pending, &mut recent, &key, true, interval);
    assert!(pending.is_empty());
    assert_eq!(recent.get(&key), Some(&(before + interval)));

    let limits = || ReconcileLimits {
        pending: 128,
        tracked: 512,
        per_peer: 16,
    };
    tokio::time::advance(Duration::from_millis(99)).await;
    assert_eq!(
        enqueue(&mut pending, &mut recent, &key, Instant::now(), limits()),
        QueueResult::RateLimited
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(
        enqueue(&mut pending, &mut recent, &key, Instant::now(), limits()),
        QueueResult::Queued
    );
    assert!(recent.is_empty());
    assert_eq!(
        enqueue(&mut pending, &mut recent, &key, Instant::now(), limits()),
        QueueResult::Coalesced
    );
}
