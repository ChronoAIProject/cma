//! Successful local joins and receiver revocation precede durable release.
use crate::agent_ownership::{Authority, OwnershipCoordinator, OwnershipError, OwnershipToken};
use crate::receiver::{drain_failure_phase, drain_revocation, DrainRevocation};
use futures_util::{stream, StreamExt};
use std::{future::Future, sync::Arc};
use tokio::{sync::Mutex, time::Instant};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_drain_spec.rs");

#[derive(Debug)]
pub struct HandoffFailure {
    phase: &'static str,
    error: OwnershipError,
}

/// The disposition after the original coordinator handoff returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyHandoffOutcome<Error> {
    AlreadyComplete,
    Released,
    Failed { phase: &'static str, error: Error },
}

/// Rule — Report release only after a settled receiver and confirmed handoff. Preserve the exact failure and phase.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures legacy_handoff_outcome_result(receipt, receivers_settled, outcome)))]
pub fn legacy_handoff_outcome<Error>(
    receipt: Result<(), Error>,
    receivers_settled: bool,
) -> LegacyHandoffOutcome<Error> {
    match receipt {
        Ok(()) if receivers_settled => LegacyHandoffOutcome::Released,
        Ok(()) => LegacyHandoffOutcome::AlreadyComplete,
        Err(error) => LegacyHandoffOutcome::Failed {
            phase: drain_failure_phase(receivers_settled),
            error,
        },
    }
}

// formal: core — Report the confirmed release or the exact failure after the coordinator handoff completes. | legacy_drain::legacy_handoff_outcome
pub async fn handoff<F: Future<Output = Result<(), OwnershipError>>>(
    coordinator: &OwnershipCoordinator,
    authority: &Arc<Authority>,
    until: Instant,
    mut revoke: impl FnMut() -> F,
) -> Result<(), HandoffFailure> {
    let mut receivers_settled = false;
    let receipt = coordinator
        .handoff_during_drain(
            authority,
            settle_receivers(&mut revoke, &mut receivers_settled),
            until,
        )
        .await;
    match legacy_handoff_outcome(receipt, receivers_settled) {
        LegacyHandoffOutcome::AlreadyComplete => Ok(()),
        LegacyHandoffOutcome::Released => {
            let correlation = authority.receiver_correlation();
            tracing::info!(parent: None, stage = "durable_release", outcome = "released",
                agent_sha256 = %correlation.agent_sha256, instance_sha256 = %correlation.instance_sha256,
                epoch = authority.token.epoch, "Agent Manager drain handoff confirmed");
            Ok(())
        }
        LegacyHandoffOutcome::Failed { phase, error } => {
            let failure = HandoffFailure { phase, error };
            authority.log_receiver_handoff_failure(
                failure.phase,
                &failure.error,
                "Agent Manager drain handoff failed",
            );
            Err(failure)
        }
    }
}

// formal: core — Retry the original revocation only when its first result allows it. | receiver::drain_revocation
async fn settle_receivers<F: Future<Output = Result<(), OwnershipError>>>(
    revoke: &mut impl FnMut() -> F,
    receivers_settled: &mut bool,
) -> Result<(), OwnershipError> {
    // Revoke carries the exact owner token. A retry after an
    // unconfirmed result revisits only unsettled receivers.
    match drain_revocation(revoke().await) {
        DrainRevocation::Confirmed => {}
        DrainRevocation::Retry => revoke().await?,
        DrainRevocation::Refused(error) => return Err(error),
    }
    *receivers_settled = true;
    Ok(())
}

/// Cap lifecycle shutdown at five seconds and retain every shorter sampled budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_drain_budget_result(remaining_ns, result)))]
pub fn lifecycle_drain_budget_ns(remaining_ns: u128) -> u64 {
    if remaining_ns <= 5_000_000_000 {
        remaining_ns as u64
    } else {
        5_000_000_000
    }
}

/// Legacy drain reports a receiver failure before a lease custody failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_drain_confirmation_result(handoffs@, custody, result)))]
pub fn legacy_drain_confirmation<Receiver, ReceiverError, CustodyError>(
    handoffs: &[Result<Receiver, ReceiverError>],
    custody: &Result<(), CustodyError>,
) -> Result<(), &'static str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= handoffs.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] handoffs@[i] is Ok,
        decreases handoffs.len() - index,
    ))]
    while index < handoffs.len() {
        if handoffs[index].is_err() {
            return Err("Agent Manager receiver drain was not confirmed");
        }
        index += 1;
    }
    match custody {
        Ok(()) => Ok(()),
        Err(_) => Err("Agent Manager lease operation drain was not confirmed"),
    }
}

/// Complete the legacy shutdown of a locally retained set of Agent authorities.
// formal: core — Serialize the drain, quiesce ownership, revoke locally, join lifecycle work, then detach and hand off the original receivers. | legacy_drain::legacy_drain_confirmation
pub async fn drain_legacy<F>(
    completed: &Mutex<bool>,
    coordinator: &OwnershipCoordinator,
    until: Instant,
    drain_lifecycle: impl FnOnce(Instant) -> F,
    detach_owner: impl Fn(&OwnershipToken),
) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    let mut drained = completed.lock().await;
    if *drained {
        return Ok(());
    }
    let custody = coordinator.quiesce_drain(until).await;
    let owned = coordinator.owned().await;
    for authority in &owned {
        authority.revoke();
    }
    drain_lifecycle(until).await?;
    let detach_owner = &detach_owner;
    let results = stream::iter(owned.into_iter().map(|authority| async move {
        detach_owner(&authority.token);
        handoff(coordinator, &authority, until, || {
            authority.settle_transports_for_shutdown(coordinator.pause_lookup())
        })
        .await
    }))
    .buffer_unordered(4)
    .collect::<Vec<_>>()
    .await;
    legacy_drain_confirmation(&results, &custody)?;
    *drained = true;
    Ok(())
}

#[cfg(test)]
#[path = "legacy_drain_tests.rs"]
mod tests;
