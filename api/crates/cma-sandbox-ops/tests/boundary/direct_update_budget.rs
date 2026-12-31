use std::time::Duration;

use cma_sandbox_ops::{
    operation_rules::{direct_update_attempt, direct_update_deadline},
    reconciliation_direct_update::{DirectAttemptOutcome, DirectTaskResult, DirectUpdateQueue},
};
use layer2_core::SandboxId;
use tokio::time::Instant;

#[test]
fn only_the_first_attempt_is_announced() {
    assert_eq!(direct_update_attempt(0, false), (1, true));
    assert_eq!(direct_update_attempt(1, true), (2, false));
    assert_eq!(direct_update_attempt(u32::MAX, true), (u32::MAX, false));
}

#[tokio::test(start_paused = true)]
async fn admission_budget_shortens_the_existing_deadline() {
    let now = Instant::now();
    let mut queue = DirectUpdateQueue::default();
    queue.ingest(
        [
            (SandboxId("sbx".into()), "early".into()),
            (SandboxId("sbx".into()), "equal".into()),
        ],
        now,
    );
    let mut early = queue.pop_ready(now).unwrap();
    let mut equal = queue.pop_ready(now).unwrap();
    early.shorten_deadline(Duration::from_secs(59), now);
    equal.shorten_deadline(Duration::from_secs(59), now);
    queue.finish(DirectTaskResult {
        entry: early,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_millis(999),
        },
    });
    queue.finish(DirectTaskResult {
        entry: equal,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_secs(1),
        },
    });
    assert_eq!(queue.next_wakeup(), Some(now + Duration::from_millis(999)));
    assert_eq!(
        queue
            .pop_ready(now + Duration::from_secs(1))
            .unwrap()
            .request_id,
        "early"
    );
    assert!(queue.next_wakeup().is_none());
    assert_eq!(direct_update_deadline(0, Some(7)), Some(7));
    assert_eq!(direct_update_deadline(0, None), None);
}

#[tokio::test(start_paused = true)]
async fn ready_selection_preserves_time_then_key_order() {
    let now = Instant::now();
    let mut queue = DirectUpdateQueue::default();
    queue.ingest(
        [
            (SandboxId("sbx".into()), "b".into()),
            (SandboxId("sbx".into()), "a".into()),
            (SandboxId("sbx".into()), "c".into()),
        ],
        now,
    );
    assert_eq!(queue.pop_ready(now).unwrap().request_id, "a");
    let second = queue.pop_ready(now).unwrap();
    assert_eq!(second.request_id, "b");
    queue.finish(DirectTaskResult {
        entry: second,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_millis(1),
        },
    });
    assert_eq!(
        queue
            .pop_ready(now + Duration::from_millis(1))
            .unwrap()
            .request_id,
        "c"
    );
    assert_eq!(
        queue
            .pop_ready(now + Duration::from_millis(1))
            .unwrap()
            .request_id,
        "b"
    );
    assert!(queue.pop_ready(now + Duration::from_millis(1)).is_none());
}

#[tokio::test(start_paused = true)]
async fn queue_full_coalesces_and_preserves_earliest_wakeup() {
    let now = Instant::now();
    let mut queue = DirectUpdateQueue::default();
    let id = SandboxId("sandbox".into());
    queue.ingest([(id.clone(), "0000".into())], now);
    let mut entry = queue.pop_ready(now).unwrap();
    entry.record_attempt();
    queue.finish(DirectTaskResult {
        entry,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_secs(2),
        },
    });
    queue.ingest(
        (1..1024).map(|index| (id.clone(), format!("{index:04}"))),
        now,
    );
    queue.ingest(
        [(id.clone(), "rejected".into()), (id.clone(), "0000".into())],
        now,
    );
    assert_eq!(queue.next_wakeup(), Some(now));
    let mut entry = queue.pop_ready(now).unwrap();
    assert_eq!(entry.request_id, "0000");
    assert_eq!(entry.attempts(), 1);

    queue.ingest([(id, "0000".into())], now);
    entry.record_attempt();
    queue.finish(DirectTaskResult {
        entry,
        outcome: DirectAttemptOutcome::Deferred {
            retry_at: now + Duration::from_secs(1),
        },
    });
    let merged = queue.pop_ready(now).unwrap();
    assert_eq!(merged.request_id, "0000");
    assert_eq!(merged.attempts(), 2);
    assert_eq!(
        (0..1023).filter(|_| queue.pop_ready(now).is_some()).count(),
        1023
    );
    assert!(queue.next_wakeup().is_none());
}
