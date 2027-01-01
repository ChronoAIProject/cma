//! Execute the Store calls for the selected receiver acquisition path.

use std::future::Future;

use cma_operation_runner::{
    fenced_timeout::Confirmed,
    receiver::{DisplacedClaimAction, WorkerReclaim},
};
use cma_sandbox_domain::status::SandboxStatus;

use super::receiver_acquisition_rules::reclaimed_receiver;

// formal: blocked — Wake immediately for retained placement or after the selected release finishes. | Store release future and discovery notification | displaced_claim_action | receiver_placement::displacement_finishes_release_before_waking_discovery
pub async fn settle_displaced_receiver<Release: Future<Output = ()>>(
    action: DisplacedClaimAction,
    release: impl FnOnce(SandboxStatus) -> Release,
    wake: impl FnOnce(),
) {
    match action {
        DisplacedClaimAction::Ignore => return,
        DisplacedClaimAction::Wake => {}
        DisplacedClaimAction::ReleaseThenWake(status) => release(status).await,
    }
    wake();
}

// formal: blocked — Poll only the selected reclaim write, checking the predecessor first for live takeover. | Store futures | worker_lease_acquisition, reclaimed_receiver | receiver_placement::receiver_reclaim_reads_and_writes_only_the_selected_route
pub async fn reclaim_receiver<Claim, Error>(
    source: WorkerReclaim,
    expired: impl Future<Output = Result<Confirmed<Claim>, Error>>,
    unclaimed: impl Future<Output = Result<Confirmed<Claim>, Error>>,
    terminated: impl Future<Output = Result<bool, Error>>,
    after_termination: impl Future<Output = Result<Confirmed<Claim>, Error>>,
) -> Result<Option<Claim>, Error> {
    let result = match source {
        WorkerReclaim::Expired => expired.await,
        WorkerReclaim::Unclaimed => unclaimed.await,
        WorkerReclaim::AfterTermination => {
            if !terminated.await? {
                return Ok(None);
            }
            after_termination.await
        }
    }?;
    Ok(reclaimed_receiver(result))
}
