use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use cma_sandbox_ops::{
    pool_cleanup::{cleanup, CleanupObservation, CleanupOutcome, CleanupPort},
    pool_cleanup_rules::*,
};

#[test]
fn pool_guard_payload_rule() {
    assert_eq!(
        pool_guard_payload(true, true, true, true, true, true),
        Ok(())
    );
    assert_eq!(
        pool_guard_payload(false, false, false, true, false, false),
        Err(GuardRefusal::Origin)
    );
    assert_eq!(
        pool_guard_payload(true, false, false, true, false, false),
        Err(GuardRefusal::Identity)
    );
    assert_eq!(
        pool_guard_payload(true, true, false, true, false, false),
        Err(GuardRefusal::Sandbox)
    );
    assert_eq!(
        pool_guard_payload(true, true, true, true, false, false),
        Err(GuardRefusal::Owner)
    );
    assert_eq!(
        pool_guard_payload(true, true, true, false, false, false),
        Err(GuardRefusal::Identity)
    );
}

#[test]
fn pool_guard_replay_rule() {
    let original = PoolClaimIdentity {
        claim_key: "claim",
        pool_id: "pool",
        claim_name: "name",
        sandbox_id: "sandbox",
        prepared: false,
    };
    assert!(pool_guard_replay(original, original));
    assert!(!pool_guard_replay(
        original,
        PoolClaimIdentity {
            pool_id: "foreign",
            ..original
        }
    ));
    assert!(!pool_guard_replay(
        original,
        PoolClaimIdentity {
            prepared: true,
            ..original
        }
    ));
}

#[test]
fn pool_guard_adopted_rule() {
    assert!(pool_guard_adopted(true, true, true, true, true));
    assert!(!pool_guard_adopted(true, true, true, true, false));
    assert!(!pool_guard_adopted(false, true, true, true, true));
}

#[test]
fn pool_cleanup_checkpoint_rule() {
    assert_eq!(
        pool_cleanup_checkpoint(true, CheckpointWrite::Recorded),
        CleanupAfterCheckpoint::RetryProvider
    );
    assert_eq!(
        pool_cleanup_checkpoint(false, CheckpointWrite::Recorded),
        CleanupAfterCheckpoint::RetryLater
    );
    assert_eq!(
        pool_cleanup_checkpoint(true, CheckpointWrite::Unavailable),
        CleanupAfterCheckpoint::RetryLater
    );
    assert_eq!(
        pool_cleanup_checkpoint(true, CheckpointWrite::Superseded),
        CleanupAfterCheckpoint::Superseded
    );
    assert_eq!(
        pool_cleanup_checkpoint(true, CheckpointWrite::Invalid),
        CleanupAfterCheckpoint::Invalid
    );
}

#[test]
fn pool_cleanup_fast_retry_rule() {
    assert!(pool_cleanup_fast_retry(true, 29));
    assert!(!pool_cleanup_fast_retry(true, 30));
    assert!(!pool_cleanup_fast_retry(false, 0));
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Observe(u8),
    Checkpoint(u8),
    BeforeSettle,
    Settle(String),
}

struct RecordingPort<'a> {
    observations: VecDeque<CleanupObservation<u8>>,
    checkpoint: CheckpointWrite,
    events: Vec<Event>,
    current: &'a AtomicBool,
    lose_before_settle: bool,
}

#[async_trait::async_trait]
impl CleanupPort for RecordingPort<'_> {
    type Checkpoint = u8;
    type Commit = u64;

    async fn observe(&mut self, checkpoint: &u8) -> CleanupObservation<u8> {
        self.events.push(Event::Observe(*checkpoint));
        self.observations.pop_front().unwrap()
    }

    async fn checkpoint(&mut self, next: &u8) -> CheckpointWrite {
        self.events.push(Event::Checkpoint(*next));
        self.checkpoint
    }

    async fn before_settle(&mut self) {
        self.events.push(Event::BeforeSettle);
        if self.lose_before_settle {
            self.current.store(false, Ordering::Relaxed);
        }
    }

    async fn settle(&mut self, evidence: &str) -> CleanupOutcome<u64> {
        self.events.push(Event::Settle(evidence.to_owned()));
        CleanupOutcome::Committed(7)
    }
}

#[tokio::test]
async fn settlement_requires_confirmed_absence_and_durable_checkpoint() {
    use CleanupObservation::{Absent, NeedsCheckpoint, Rejected, Retry};
    use Event::{BeforeSettle, Checkpoint, Observe, Settle};

    let current = AtomicBool::new(true);
    let live = || current.load(Ordering::Relaxed);
    let mut port = RecordingPort {
        observations: [NeedsCheckpoint(2), Absent("exact-evidence".into())].into(),
        checkpoint: CheckpointWrite::Recorded,
        events: Vec::new(),
        current: &current,
        lose_before_settle: false,
    };
    assert_eq!(
        cleanup(&mut port, &1, &live).await,
        CleanupOutcome::Committed(7)
    );
    assert_eq!(
        port.events,
        [
            Observe(1),
            Checkpoint(2),
            Observe(2),
            BeforeSettle,
            Settle("exact-evidence".into())
        ]
    );

    // A second checkpoint is persisted, but provider deletion is not repeated in the same pass.
    port.observations = [NeedsCheckpoint(2), NeedsCheckpoint(3)].into();
    port.events.clear();
    assert_eq!(cleanup(&mut port, &1, &live).await, CleanupOutcome::Retry);
    assert_eq!(
        port.events,
        [Observe(1), Checkpoint(2), Observe(2), Checkpoint(3)]
    );

    // A failed checkpoint write can neither repeat the native delete nor settle.
    port.observations = [NeedsCheckpoint(2)].into();
    port.checkpoint = CheckpointWrite::Unavailable;
    port.events.clear();
    assert_eq!(cleanup(&mut port, &1, &live).await, CleanupOutcome::Retry);
    assert_eq!(port.events, [Observe(1), Checkpoint(2)]);

    for (observation, expected) in [
        (Retry, CleanupOutcome::Retry),
        (Rejected, CleanupOutcome::Rejected),
    ] {
        port.observations = [observation].into();
        port.events.clear();
        assert_eq!(cleanup(&mut port, &1, &live).await, expected);
        assert_eq!(port.events, [Observe(1)]);
    }

    port.observations = [Absent("exact-evidence".into())].into();
    port.lose_before_settle = true;
    port.events.clear();
    assert_eq!(
        cleanup(&mut port, &1, &live).await,
        CleanupOutcome::CustodyLost
    );
    assert_eq!(port.events, [Observe(1), BeforeSettle]);
}
