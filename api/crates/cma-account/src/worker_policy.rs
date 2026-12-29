//! Decisions for committing and publishing an account erasure step.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worker_policy_spec.rs");

/// The next action after a durable store commit attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerCommit<E> {
    Confirmed,
    Lost,
    ReadBack,
    Refused(E),
}

/// Preserve the store failure or require exact readback after an uncertain write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_commit_rule(outcome, result)))]
pub fn plan_worker_commit<E>(outcome: Result<(), (E, bool, bool)>) -> WorkerCommit<E> {
    match outcome {
        Ok(()) => WorkerCommit::Confirmed,
        Err((_, true, _)) => WorkerCommit::Lost,
        Err((_, false, true)) => WorkerCommit::ReadBack,
        Err((error, false, false)) => WorkerCommit::Refused(error),
    }
}

/// The identity and ordered notification action for an observed commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerPublication<I> {
    Lost(I),
    Acknowledge(I),
    PublishCompletionThenAcknowledge(I),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_publication_rule(id, committed, completed, result)))]
pub fn plan_worker_publication<I>(id: I, committed: bool, completed: bool) -> WorkerPublication<I> {
    if !committed {
        WorkerPublication::Lost(id)
    } else if completed {
        WorkerPublication::PublishCompletionThenAcknowledge(id)
    } else {
        WorkerPublication::Acknowledge(id)
    }
}

/// A final scan may complete with evidence, record residue, or refuse contradictory input.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FinalScan<C> {
    Complete(C),
    BlockOnResidue,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures final_scan_rule(clean, checkpoint, result)))]
pub fn plan_final_scan<C>(clean: bool, checkpoint: Option<C>) -> FinalScan<C> {
    match (clean, checkpoint) {
        (true, Some(evidence)) => FinalScan::Complete(evidence),
        (false, None) => FinalScan::BlockOnResidue,
        (true, None) | (false, Some(_)) => FinalScan::Invalid,
    }
}
