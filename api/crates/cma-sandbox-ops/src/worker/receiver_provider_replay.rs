//! Select the original Store evidence for receiver provider replay.

use std::future::Future;

use cma_operation_runner::receiver::{cold_rollback_step, ColdRollbackEvidence, ColdRollbackRead};

// formal: blocked — Poll the rollback journal, detached Claim and retained Claim guard in the exact selected order. | Store futures | cold_rollback_step | receiver_provider_replay::cold_rollback_reads_stop_at_the_first_evidence_or_store_error
pub async fn cold_rollback_evidence<E>(
    journal: impl Future<Output = Result<bool, E>>,
    detached: impl Future<Output = Result<bool, E>>,
    guard: impl Future<Output = Result<bool, E>>,
) -> Result<bool, E> {
    use ColdRollbackEvidence::{Absent, Confirmed, Failed, Read};
    use ColdRollbackRead::{AllocationJournal, DetachedClaim, RetainedClaimGuard};

    let plan = cold_rollback_step(AllocationJournal, journal.await);
    let plan = match plan {
        Read(DetachedClaim) => cold_rollback_step(DetachedClaim, detached.await),
        terminal => terminal,
    };
    let plan = match plan {
        Read(RetainedClaimGuard) => cold_rollback_step(RetainedClaimGuard, guard.await),
        terminal => terminal,
    };
    match plan {
        Confirmed => Ok(true),
        Absent => Ok(false),
        Failed(error) => Err(error),
        Read(_) => unreachable!("the retained Claim guard completes the rollback reads"),
    }
}
