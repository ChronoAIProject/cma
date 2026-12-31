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

#[test]
fn cleanup_port_observations_preserve_refusals_and_evidence() {
    assert!(matches!(
        cleanup_provider_observation(Ok(ProviderClaimObservation::<u8>::Absent("absent".into()))),
        CleanupObservation::Absent(evidence) if evidence == "absent"
    ));
    assert!(matches!(
        cleanup_provider_observation(Ok(ProviderClaimObservation::NeedsCheckpoint(9u8))),
        CleanupObservation::NeedsCheckpoint(9)
    ));
    assert!(matches!(
        cleanup_provider_observation::<u8>(Ok(ProviderClaimObservation::Terminating)),
        CleanupObservation::Retry
    ));
    assert!(matches!(
        cleanup_provider_observation::<u8>(Err(ProviderCleanupFailure::Rejected)),
        CleanupObservation::Rejected
    ));
    assert!(matches!(
        cleanup_provider_observation::<u8>(Err(ProviderCleanupFailure::Unavailable)),
        CleanupObservation::Retry
    ));
    for (write, expected) in [
        (Ok(true), CheckpointWrite::Recorded),
        (Ok(false), CheckpointWrite::Superseded),
        (
            Err(CleanupWriteFailure::Unavailable),
            CheckpointWrite::Unavailable,
        ),
        (Err(CleanupWriteFailure::Invalid), CheckpointWrite::Invalid),
        (
            Err(CleanupWriteFailure::Superseded),
            CheckpointWrite::Superseded,
        ),
    ] {
        assert_eq!(cleanup_checkpoint_write(write), expected);
    }
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::Committed(8), 9u8),
        CleanupWorkerReply::Settled(8)
    ));
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::Superseded, 9u8),
        CleanupWorkerReply::Settled(9)
    ));
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::Rejected, 9u8),
        CleanupWorkerReply::AuthorityMismatch
    ));
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::Invalid, 9u8),
        CleanupWorkerReply::InvalidPayload
    ));
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::Retry, 9u8),
        CleanupWorkerReply::Unavailable
    ));
    assert!(matches!(
        cleanup_worker_reply(CleanupOutcome::CustodyLost, 9u8),
        CleanupWorkerReply::CustodyLost
    ));
}

#[derive(Debug, PartialEq, Eq)]
enum SettlementEvent {
    Commit(String),
    Published(String, u8, Option<u16>),
    Wake(u16),
}

struct SettlementRecorder {
    response: Option<Result<CleanupCommit<u8, u16>, CleanupWriteFailure>>,
    calls: std::sync::Mutex<Vec<SettlementEvent>>,
}

#[async_trait::async_trait]
impl cma_sandbox_ops::pool_cleanup_delivery::CleanupSettlementPort for SettlementRecorder {
    type Disposition = u8;
    type Pool = u16;

    async fn commit(
        &mut self,
        evidence: &str,
    ) -> Result<CleanupCommit<u8, u16>, CleanupWriteFailure> {
        self.calls
            .lock()
            .unwrap()
            .push(SettlementEvent::Commit(evidence.into()));
        self.response.take().unwrap()
    }

    fn committed(&self, evidence: &str, disposition: &u8, pool: Option<&u16>) {
        self.calls.lock().unwrap().push(SettlementEvent::Published(
            evidence.into(),
            *disposition,
            pool.copied(),
        ));
    }

    fn wake(&self, pool: &u16) {
        self.calls
            .lock()
            .unwrap()
            .push(SettlementEvent::Wake(*pool));
    }
}

#[tokio::test]
async fn settlement_reports_only_the_committed_decrement() {
    use cma_sandbox_ops::pool_cleanup_delivery::settle_claim;
    use SettlementEvent::{Commit, Published, Wake};

    for (response, status, events) in [
        (
            Ok(CleanupCommit {
                disposition: 21,
                pool: Some(27),
                deferred: true,
            }),
            CleanupOutcome::Retry,
            vec![Commit("absence".into())],
        ),
        (
            Ok(CleanupCommit {
                disposition: 21,
                pool: Some(27),
                deferred: false,
            }),
            CleanupOutcome::Committed(21),
            vec![
                Commit("absence".into()),
                Published("absence".into(), 21, Some(27)),
                Wake(27),
            ],
        ),
        (
            Ok(CleanupCommit {
                disposition: 29,
                pool: None,
                deferred: false,
            }),
            CleanupOutcome::Committed(29),
            vec![
                Commit("absence".into()),
                Published("absence".into(), 29, None),
            ],
        ),
        (
            Err(CleanupWriteFailure::Unavailable),
            CleanupOutcome::Retry,
            vec![Commit("absence".into())],
        ),
        (
            Err(CleanupWriteFailure::Invalid),
            CleanupOutcome::Invalid,
            vec![Commit("absence".into())],
        ),
        (
            Err(CleanupWriteFailure::Superseded),
            CleanupOutcome::Superseded,
            vec![Commit("absence".into())],
        ),
    ] {
        let mut port = SettlementRecorder {
            response: Some(response),
            calls: std::sync::Mutex::new(Vec::new()),
        };
        assert_eq!(settle_claim(&mut port, "absence").await, status);
        assert_eq!(port.calls.into_inner().unwrap(), events);
    }
}
