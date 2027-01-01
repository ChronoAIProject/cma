use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use cma_conversation_service::poke_outbound::{enqueue, Hint, QueueResult};
use cma_conversation_service::reconcile_wake::{complete, ReconcileLimits};
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Work {
    Command,
    WarmPool,
}

fn limits() -> ReconcileLimits {
    ReconcileLimits {
        pending: 128,
        tracked: 512,
        per_peer: 1,
    }
}

#[tokio::test(start_paused = true)]
async fn a_warm_pool_wake_carries_the_existing_deadline_and_exact_key() {
    let mut pending = BTreeSet::new();
    let mut recent = BTreeMap::new();
    let warm = ("owner".to_owned(), 4, Work::WarmPool);
    let command = ("owner".to_owned(), 4, Work::Command);
    let next = ("other".to_owned(), 5, Work::Command);
    let now = Instant::now();
    let until = now + Duration::from_millis(100);
    let warm_pool = |kind: &Work| *kind == Work::WarmPool;
    recent.insert(warm.clone(), until);
    recent.insert(command.clone(), until);

    assert_eq!(
        enqueue(
            &mut pending,
            &mut recent,
            &command,
            now,
            limits(),
            warm_pool
        ),
        QueueResult::RateLimited
    );
    assert_eq!(
        enqueue(&mut pending, &mut recent, &warm, now, limits(), warm_pool),
        QueueResult::Queued {
            delay_until: Some(until)
        }
    );
    assert_eq!(
        enqueue(&mut pending, &mut recent, &warm, now, limits(), warm_pool),
        QueueResult::Coalesced
    );

    tokio::time::advance(Duration::from_millis(100)).await;
    let now = Instant::now();
    assert_eq!(
        enqueue(
            &mut pending,
            &mut recent,
            &command,
            now,
            limits(),
            warm_pool
        ),
        QueueResult::Full
    );
    assert_eq!(
        enqueue(&mut pending, &mut recent, &next, now, limits(), warm_pool),
        QueueResult::Queued { delay_until: None }
    );
    assert!(recent.is_empty());
    assert!(!pending.contains(&command));
    assert_eq!(pending, BTreeSet::from([warm.clone(), next.clone()]));

    complete(
        &mut pending,
        &mut recent,
        &warm,
        false,
        Duration::from_millis(100),
    );
    assert_eq!(pending, BTreeSet::from([next]));
    assert!(recent.is_empty());
    assert_eq!(
        enqueue(
            &mut pending,
            &mut recent,
            &command,
            now,
            limits(),
            warm_pool
        ),
        QueueResult::Queued { delay_until: None }
    );
    complete(
        &mut pending,
        &mut recent,
        &command,
        true,
        Duration::from_millis(100),
    );
    assert_eq!(
        recent.get(&command),
        Some(&(now + Duration::from_millis(100)))
    );
    assert!(!recent.contains_key(&warm));
}

#[test]
fn a_poke_wire_hint_preserves_the_original_shard_field() {
    let hint = Hint { shard_id: 19 };
    assert_eq!(serde_json::to_string(&hint).unwrap(), r#"{"shard_id":19}"#);
    assert_eq!(
        serde_json::from_str::<Hint>(r#"{"shard_id":19}"#)
            .unwrap()
            .shard_id,
        19
    );
    assert!(serde_json::from_str::<Hint>(r#"{"shard_id":19,"extra":0}"#).is_err());
}
