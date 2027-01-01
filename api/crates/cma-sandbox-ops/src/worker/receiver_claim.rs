//! Acquire the admitted Sandbox lease and confirm its selected dispatch.

use std::future::Future;

use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, Outcome};
use tokio::time::Instant;

use super::receiver_acquisition::{
    confirm_receiver_dispatch, finish_receiver_qualification, select_receiver_dispatch,
};
use super::receiver_acquisition_rules::{
    scoped_execution_counted, ObservedProviderEntry, ReceiverDispatch, ReceiverDispatchSource,
};

// formal: blocked — Finish execution before releasing a superseded or failed claim and retain the original error. | Store and provider futures | scoped_execution_counted | receiver_incarnation::scoped_execution_releases_only_lost_or_failed_claims
pub async fn settle_scoped_execution<Error>(
    execute: impl Future<Output = Result<Outcome, Error>>,
    release: impl Future<Output = ()>,
) -> Result<bool, Error> {
    match execute.await {
        Ok(outcome) if scoped_execution_counted(outcome) => Ok(true),
        Ok(_) => {
            release.await;
            Ok(false)
        }
        Err(error) => {
            release.await;
            Err(error)
        }
    }
}

/// A selected worker lease with the original phase used by its Store calls.
pub struct AcquiredWorkerLease<Phase> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub phase: Phase,
}

// formal: blocked — Observe admission, acquire its lease, then finish qualification using the final claim for displacement. | Store, provider and routing futures | receiver_candidate_scoped, worker_lease_acquisition, receiver_qualification_displaced | receiver_incarnation::acquisition_keeps_the_selected_phase_and_final_claim
pub async fn drive_receiver_acquisition<Phase, Claim, Error, Acquire, Qualify, Displace>(
    observation: impl Future<Output = Result<Option<(OperationContext, (i64, Instant))>, Error>>,
    acquire: impl FnOnce(OperationContext, (i64, Instant)) -> Acquire,
    qualify: impl FnOnce(AcquiredWorkerLease<Phase>) -> Qualify,
    displace: impl FnOnce(OperationContext) -> Displace,
) -> Result<Option<Claim>, Error>
where
    Acquire: Future<Output = Result<Option<AcquiredWorkerLease<Phase>>, Error>>,
    Qualify: Future<Output = (OperationContext, Result<Option<Claim>, Error>)>,
    Displace: Future<Output = ()>,
{
    let Some((incumbent, sample)) = observation.await? else {
        return Ok(None);
    };
    let Some(lease) = acquire(incumbent, sample).await? else {
        return Ok(None);
    };
    let (claim, qualified) = qualify(lease).await;
    finish_receiver_qualification(qualified, async move { displace(claim).await }).await
}

/// The exact claim and clock observed when a receiver challenge finishes.
pub struct ReceiverChallengeResult<Proof, Receiver, Error> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub result: Result<Option<ReceiverDispatchSource<Instant, Proof, Receiver>>, Error>,
}

// formal: blocked — Adopt the exact challenged claim and clock, then confirm the selected provider or receiver dispatch. | Store and receiver futures and live routing | provider_dispatch_source, receiver_dispatch, receiver_claim_gate | receiver_incarnation::receiver_entry_confirms_the_exact_selected_dispatch
pub async fn confirm_receiver_entry<Proof, Receiver, Error, Challenge, Confirm>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    entry: ObservedProviderEntry<Instant, Proof>,
    challenge: impl FnOnce(OperationContext, Option<(i64, Instant)>) -> Challenge,
    confirm: impl FnOnce(OperationContext) -> Confirm,
    placement: impl FnOnce() -> bool,
) -> Result<Option<ReceiverDispatch<Instant, Proof, Receiver>>, Error>
where
    Challenge: Future<Output = ReceiverChallengeResult<Proof, Receiver, Error>>,
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
{
    let Some(source) = select_receiver_dispatch(entry, async {
        let observed = challenge(claim.clone(), *clock).await;
        *claim = observed.claim;
        *clock = observed.clock;
        observed.result
    })
    .await?
    else {
        return Ok(None);
    };
    confirm_receiver_dispatch(
        claim,
        source,
        async { confirm(claim.clone()).await },
        placement,
    )
    .await
}
