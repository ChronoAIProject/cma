//! Settle an aborted pool claim only after the provider confirms absence.

use crate::pool_cleanup_rules::{pool_cleanup_checkpoint, CheckpointWrite, CleanupAfterCheckpoint};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupObservation<C> {
    Absent(String),
    NeedsCheckpoint(C),
    Retry,
    Rejected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CleanupOutcome<W> {
    Committed(W),
    Retry,
    Invalid,
    Rejected,
    Superseded,
    CustodyLost,
}

/// The caller supplies the real confirmed-absence observation and the
/// existing fenced transaction. A checkpoint must be durably recorded before
/// the provider request may be repeated.
#[async_trait::async_trait]
pub trait CleanupPort: Send {
    type Checkpoint: Send + Sync;
    type Commit;

    async fn observe(
        &mut self,
        checkpoint: &Self::Checkpoint,
    ) -> CleanupObservation<Self::Checkpoint>;
    async fn checkpoint(&mut self, checkpoint: &Self::Checkpoint) -> CheckpointWrite;
    async fn before_settle(&mut self);
    async fn settle(&mut self, evidence: &str) -> CleanupOutcome<Self::Commit>;
}

// formal: blocked — Await independently fenced checkpoint and settlement writes around the provider's real absence observation | pool_cleanup::settlement_requires_confirmed_absence_and_durable_checkpoint
pub async fn cleanup<P: CleanupPort>(
    port: &mut P,
    checkpoint: &P::Checkpoint,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> CleanupOutcome<P::Commit> {
    if !current() {
        return CleanupOutcome::CustodyLost;
    }
    let mut observation = port.observe(checkpoint).await;
    let mut first = true;
    let evidence = loop {
        match observation {
            CleanupObservation::Absent(evidence) => break evidence,
            CleanupObservation::Retry => return CleanupOutcome::Retry,
            CleanupObservation::Rejected => return CleanupOutcome::Rejected,
            CleanupObservation::NeedsCheckpoint(next) => {
                if !current() {
                    return CleanupOutcome::CustodyLost;
                }
                match pool_cleanup_checkpoint(first, port.checkpoint(&next).await) {
                    CleanupAfterCheckpoint::RetryProvider => {
                        if !current() {
                            return CleanupOutcome::CustodyLost;
                        }
                        first = false;
                        observation = port.observe(&next).await;
                    }
                    CleanupAfterCheckpoint::RetryLater => return CleanupOutcome::Retry,
                    CleanupAfterCheckpoint::Invalid => return CleanupOutcome::Invalid,
                    CleanupAfterCheckpoint::Superseded => return CleanupOutcome::Superseded,
                }
            }
        }
    };
    port.before_settle().await;
    if !current() {
        return CleanupOutcome::CustodyLost;
    }
    port.settle(&evidence).await
}
