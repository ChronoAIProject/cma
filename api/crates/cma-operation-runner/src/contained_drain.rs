//! Drain observations shared by the Agent Manager shutdown paths.

use crate::agent_ownership::{remaining_ns, OwnershipCoordinator, OwnershipToken, Settlement};
use crate::drain_episode::DrainEpisode;
use crate::legacy_drain::legacy_drain_confirmation;
use crate::ownership::lease_span_is_live;
use crate::receiver::DrainCause;
use futures_util::{stream, StreamExt};
use std::{future::Future, sync::OnceLock, time::Duration};
use tokio::{sync::Mutex, task::JoinHandle, time::Instant};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("contained_drain_spec.rs");

/// An ownership failure during expiry recovery needs the original expiry observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supervisor_expiry_sample_result(receipt, allow_expiry, result)))]
pub fn supervisor_expiry_sample(
    receipt: Result<Result<(), ()>, bool>,
    allow_expiry: bool,
) -> bool {
    allow_expiry && matches!(receipt, Ok(Err(())))
}

/// Resolve a retained supervisor after observing its exit.
/// An error receipt carries whether Tokio reported cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supervisor_exit_result(receipt, confirmed_expiry, result)))]
pub fn supervisor_exit(
    receipt: Result<Result<(), ()>, bool>,
    confirmed_expiry: bool,
) -> Result<(), &'static str> {
    match receipt {
        Ok(Ok(())) | Err(true) => Ok(()),
        Ok(Err(())) if confirmed_expiry => Ok(()),
        Ok(Err(())) => Err("Agent Manager supervisor reported an ownership failure"),
        Err(false) => Err("Agent Manager supervisor terminated unexpectedly"),
    }
}

/// The contained path reports supervisor, custody, then receiver failure in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contained_drain_confirmation_result(supervisor, custody, handoffs@, result)))]
pub fn contained_drain_confirmation<'a, Receiver, ReceiverError, CustodyError>(
    supervisor: &'a Result<(), String>,
    custody: &Result<(), CustodyError>,
    handoffs: &[Result<Receiver, ReceiverError>],
) -> Result<(), &'a str> {
    if let Err(reason) = supervisor {
        return Err(reason.as_str());
    }
    if custody.is_err() {
        return Err("Agent Manager lease operation drain was not confirmed");
    }
    legacy_drain_confirmation(handoffs, &Ok::<(), ()>(()))
}

/// Whether this attempt needs to withdraw a live member or confirm its expiry.
#[derive(Clone, Copy)]
pub enum DrainMembership {
    Live(DrainCause),
    Expired,
}

/// The existing shutdown state used to run or rejoin one drain episode.
pub struct DrainState<'a> {
    pub coordinator: &'a OwnershipCoordinator,
    pub episode: &'a OnceLock<DrainEpisode>,
    pub supervisor: DrainSupervisor<'a>,
}

/// The existing supervisor task and its retained first observation.
pub struct DrainSupervisor<'a> {
    pub task: &'a Mutex<Option<JoinHandle<Result<(), ()>>>>,
    pub outcome: &'a OnceLock<Result<(), String>>,
}

// formal: core — Join the same task within the capped wait, abort only on timeout and cache its classified exit under the original lock. | contained_drain::supervisor_exit
pub async fn join_supervisor(
    supervisor: DrainSupervisor<'_>,
    until: Instant,
    allow_expiry: bool,
    failed_by_expiry: impl FnOnce() -> bool,
) -> Result<(), String> {
    let mut retained = tokio::time::timeout_at(until, supervisor.task.lock())
        .await
        .map_err(|_| "Agent Manager supervisor join was not confirmed")?;
    if let Some(outcome) = supervisor.outcome.get() {
        return outcome.clone();
    }
    let Some(task) = retained.as_mut() else {
        return Ok(());
    };
    let cap = Instant::now() + Duration::from_secs(2);
    let cooperative_until = if lease_span_is_live(remaining_ns(until, cap)) {
        cap
    } else {
        until
    };
    let result = match tokio::time::timeout_at(cooperative_until, &mut *task).await {
        Ok(result) => result,
        Err(_) => {
            task.abort();
            tokio::time::timeout_at(until, &mut *task)
                .await
                .map_err(|_| "Agent Manager supervisor termination was not confirmed")?
        }
    };
    let receipt = result.map_err(|error| error.is_cancelled());
    let confirmed_expiry = supervisor_expiry_sample(receipt, allow_expiry) && failed_by_expiry();
    let outcome = supervisor_exit(receipt, confirmed_expiry).map_err(str::to_owned);
    // A cancelled caller must not forget a supervisor result it consumed.
    let outcome = supervisor.outcome.get_or_init(|| outcome).clone();
    retained.take();
    outcome
}

// formal: core — Confirm an expired membership before anything drains, run the drain once in its shared episode and stop the process member when it fails. | agent_ownership::local_custody_rules::expiry_may_be_confirmed
pub async fn drain_with_membership<Lifecycle, Legacy>(
    state: DrainState<'_>,
    process_until: Instant,
    membership: DrainMembership,
    stop_admission: impl FnOnce(),
    drain_lifecycle: impl FnOnce(Instant) -> Lifecycle,
    drain_legacy: impl FnOnce(Instant) -> Legacy,
    detach_owner: impl Fn(&OwnershipToken),
) -> Result<(), String>
where
    Lifecycle: Future<Output = Result<(), String>>,
    Legacy: Future<Output = Result<(), String>>,
{
    let DrainState {
        coordinator,
        episode,
        supervisor,
    } = state;
    let cause = match membership {
        DrainMembership::Live(cause) => cause,
        DrainMembership::Expired => {
            coordinator
                .confirm_expired_membership(process_until)
                .await
                .map_err(|error| {
                    format!("Agent Manager membership expiry was not confirmed: {error}")
                })?;
            DrainCause::OwnershipFailure
        }
    };
    let episode = episode.get_or_init(|| {
        let episode = DrainEpisode::new(cause, process_until);
        stop_admission();
        episode
    });
    let result = episode
        .run(withdraw_and_drain(
            coordinator,
            episode,
            supervisor,
            membership,
            drain_lifecycle,
            drain_legacy,
            detach_owner,
        ))
        .await;
    if result.is_err() {
        coordinator.fail().await;
        // Aborting does not prove durable rollback. Keep the original cutoff.
        let _ = coordinator.abort_operations_until(episode.until).await;
    }
    result
}

// formal: core — Withdraw a live membership once, join the supervisor and finish through the drain of the failure policy. | contained_drain::contained_drain_confirmation
async fn withdraw_and_drain<Lifecycle, Legacy>(
    coordinator: &OwnershipCoordinator,
    episode: &DrainEpisode,
    supervisor: DrainSupervisor<'_>,
    membership: DrainMembership,
    drain_lifecycle: impl FnOnce(Instant) -> Lifecycle,
    drain_legacy: impl FnOnce(Instant) -> Legacy,
    detach_owner: impl Fn(&OwnershipToken),
) -> Result<(), String>
where
    Lifecycle: Future<Output = Result<(), String>>,
    Legacy: Future<Output = Result<(), String>>,
{
    if matches!(membership, DrainMembership::Live(_)) {
        episode
            .membership_withdrawn
            .get_or_try_init(|| coordinator.confirm_draining(episode.until))
            .await
            .map_err(|error| {
                format!("Agent Manager draining membership was not confirmed: {error}")
            })?;
    }
    let contains_failures = coordinator.contains_failures();
    let supervisor = join_supervisor(supervisor, episode.until, false, || false).await;
    if contains_failures {
        finish_contained_drain(
            coordinator,
            episode.until,
            supervisor,
            drain_lifecycle,
            detach_owner,
        )
        .await
    } else {
        let custody = drain_legacy(episode.until).await;
        supervisor.and(custody)
    }
}

// formal: core — Await bounded lifecycle completion and exact receiver handoffs before applying the checked refusal precedence. | contained_drain::contained_drain_confirmation
async fn finish_contained_drain<Lifecycle>(
    coordinator: &OwnershipCoordinator,
    until: Instant,
    supervisor: Result<(), String>,
    drain_lifecycle: impl FnOnce(Instant) -> Lifecycle,
    detach_owner: impl Fn(&OwnershipToken),
) -> Result<(), String>
where
    Lifecycle: Future<Output = Result<(), String>>,
{
    let custody = coordinator.quiesce_drain(until).await;
    drain_lifecycle(until).await?;
    let authorities = coordinator.owned().await;
    let detach_owner = &detach_owner;
    let results = stream::iter(authorities)
        .map(|authority| async move {
            detach_owner(&authority.token);
            let result = coordinator.drain_authority_until(&authority, until).await;
            tracing::info!(parent: None,
                stage = "receiver_drain",
                outcome = contained_receiver_label(&result),
                epoch = authority.token.epoch,
                "Agent Manager receiver drain result"
            );
            result
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    contained_drain_confirmation(&supervisor, &custody, &results).map_err(str::to_owned)
}

/// Report receiver release, supersession or incomplete settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contained_receiver_label_result(settlement, result)))]
pub fn contained_receiver_label<Error>(settlement: &Result<Settlement, Error>) -> &'static str {
    match settlement {
        Ok(Settlement::Released) => "released",
        Ok(Settlement::Superseded { .. }) => "superseded",
        Err(_) => "incomplete",
    }
}

#[cfg(test)]
#[path = "contained_drain_tests.rs"]
mod tests;
