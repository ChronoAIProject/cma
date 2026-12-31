//! Renewal deadlines progress independently of retirement and receiver IO.

use crate::agent_ownership::{
    Authority, MaintenanceStep, MembershipUpdate, OwnershipCoordinator, OwnershipError,
    HEARTBEAT_INTERVAL_MS,
};
use crate::receiver_maintenance::{
    membership_refresh_action, observe_maintenance_failure, MembershipRefresh, MembershipRefreshAction,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use futures_util::{TryStream, TryStreamExt};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("manager_renewal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct RenewalFailure {
    pub phase: &'static str,
    pub error: OwnershipError,
}

/// An observed maintenance stop can finish normally only during drain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_stop_result(phase, draining, result)))]
pub fn renewal_stop(phase: &'static str, draining: bool) -> Result<(), RenewalFailure> {
    if draining {
        Ok(())
    } else {
        Err(RenewalFailure { phase, error: OwnershipError::Stale })
    }
}

/// A failed supervisor reports the original error class and signals loss only outside drain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_failure_effects_result(error, during_drain, result)))]
pub fn renewal_failure_effects(error: &OwnershipError, during_drain: bool) -> (&'static str, bool) {
    let kind = match error {
        OwnershipError::Stale => "stale",
        OwnershipError::IncompatibleProtocol => "incompatible_protocol",
        OwnershipError::Invalid(_) => "invalid",
        OwnershipError::Unavailable(_) => "unavailable",
    };
    (kind, !during_drain)
}

/// Evidence or the one observation still needed after a membership refresh.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RenewalRefreshReceipt {
    ObserveView,
    ObserveDrain,
    Unavailable,
    Failed(OwnershipError),
}

/// A successful refresh needs the view. A stale refresh needs the drain latch.
/// An uncertain result is retried and definitive failures retain their payloads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_refresh_receipt_result(refresh, result)))]
pub fn renewal_refresh_receipt(refresh: Result<(), OwnershipError>) -> RenewalRefreshReceipt {
    match refresh {
        Ok(()) => RenewalRefreshReceipt::ObserveView,
        Err(OwnershipError::Stale) => RenewalRefreshReceipt::ObserveDrain,
        Err(OwnershipError::Unavailable(_)) => RenewalRefreshReceipt::Unavailable,
        Err(error) => RenewalRefreshReceipt::Failed(error),
    }
}

/// Record the observed watch variant as membership refresh evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_refresh_view_result(confirmed, result)))]
pub fn renewal_refresh_view(confirmed: bool) -> MembershipRefresh<OwnershipError> {
    if confirmed {
        MembershipRefresh::Confirmed
    } else {
        MembershipRefresh::Unconfirmed
    }
}

// formal: core — Report the observed supervisor failure and apply the checked drain-sensitive signal. | manager_renewal::renewal_failure_effects
pub async fn finish(coordinator: &OwnershipCoordinator, result: Result<(), RenewalFailure>) {
    if let Err(failure) = result {
        // maintain() can wake failed() before returning its error. Shutdown may
        // already have begun draining by the time this result is handled.
        let during_drain = coordinator.is_draining();
        let (error_kind, signal_failure) = renewal_failure_effects(&failure.error, during_drain);
        tracing::error!(
            phase = failure.phase,
            scope = "process",
            error_kind,
            during_drain,
            "Agent Manager lost membership or ownership; restarting is required"
        );
        if signal_failure {
            coordinator.fail().await;
        }
    }
}

// formal: core — Renew under the failure policy at the original cadence, publish only the newest candidates and end through the drain gate. | manager_renewal::renewal_stop
async fn renew_ownership(
    coordinator: &OwnershipCoordinator,
    latest: &tokio::sync::watch::Sender<Vec<Arc<Authority>>>,
    confirmed: &impl Fn(Instant),
) -> Result<(), RenewalFailure> {
    let period = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    // A store timeout can coincide with membership expiry. The supervisor
    // must report lost ownership once the local lease no longer permits work.
    let failure = |error| RenewalFailure {
        phase: "ownership_maintenance",
        error: observe_maintenance_failure(error, || coordinator.membership_expired()),
    };
    if coordinator.contains_failures() {
        let mut next_at = Instant::now() + period;
        loop {
            tokio::select! {
                biased;
                _ = coordinator.maintenance_stopped() => {
                    return renewal_stop("ownership_maintenance", coordinator.is_draining());
                }
                _ = tokio::time::sleep_until(next_at) => (),
            }
            let started = Instant::now();
            match coordinator.maintain_step().await.map_err(failure)? {
                MaintenanceStep::Confirmed {
                    hints,
                    next_at: next,
                } => {
                    confirmed(started);
                    latest.send_replace(hints);
                    next_at = next;
                }
                MaintenanceStep::RetryAt(next) => next_at = next,
                MaintenanceStep::Draining => return Ok(()),
            }
        }
    }
    let mut ticks = tokio::time::interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        if coordinator.is_draining() {
            return Ok(());
        }
        let started = Instant::now();
        let candidates = match coordinator
            .maintain_legacy_confirmed()
            .await
            .map_err(failure)?
        {
            Some(candidates) => {
                confirmed(started);
                candidates
            }
            None => Vec::new(),
        };
        latest.send_replace(candidates);
    }
}

/// Receiver housekeeping ends with its renewal or as soon as the process drains.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_housekeeping_result(open, draining, result)))]
pub fn receiver_housekeeping_ends(open: bool, draining: bool) -> bool {
    !open || draining
}

// formal: core — Wait for new candidates or the retry tick, then hand only the newest ones to the receiver work. | manager_renewal::receiver_housekeeping_ends
async fn keep_receivers<F, Work>(
    coordinator: &OwnershipCoordinator,
    changes: &mut tokio::sync::watch::Receiver<Vec<Arc<Authority>>>,
    work: &mut F,
) -> Result<(), RenewalFailure>
where
    F: FnMut(Vec<Arc<Authority>>) -> Work,
    Work: Future<Output = Result<(), OwnershipError>>,
{
    let period = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
    let mut ticks = tokio::time::interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let open = tokio::select! {
            changed = changes.changed() => changed.is_ok(),
            _ = ticks.tick(), if coordinator.contains_failures() => true,
        };
        if receiver_housekeeping_ends(open, coordinator.is_draining()) {
            break;
        }
        let candidates = {
            let latest = changes.borrow_and_update();
            (*latest).clone()
        };
        work(candidates).await.map_err(|error| RenewalFailure {
            phase: "receiver_housekeeping",
            error,
        })?;
    }
    Ok(())
}

// formal: blocked — Keep the renewal first among four concurrent loops and end with the first result. | manager_renewal::tests::the_renewal_ends_first_and_every_loop_keeps_its_phase
pub async fn run_observed<F, Work>(
    coordinator: Arc<OwnershipCoordinator>,
    mut work: F,
    confirmed: impl Fn(Instant),
) -> Result<(), RenewalFailure>
where
    F: FnMut(Vec<Arc<Authority>>) -> Work,
    Work: Future<Output = Result<(), OwnershipError>>,
{
    // Retain only the newest bounded candidate set while housekeeping is busy.
    // No receiver operation runs on the renewal future's critical path.
    let (latest, mut changes) = tokio::sync::watch::channel(Vec::new());
    let renewing = renew_ownership(&coordinator, &latest, &confirmed);
    let housekeeping = keep_receivers(&coordinator, &mut changes, &mut work);
    tokio::select! {
        biased;
        result = renewing => result,
        result = housekeeping => result,
        result = maintain_membership_view(&coordinator) => result,
        result = maintain_lifecycle_leases(&coordinator) => result,
    }
}

// formal: core — Await the watch and retry clock, sample only the evidence selected from the receipt and apply membership_refresh_action. | manager_renewal::renewal_refresh_receipt
async fn maintain_membership_view(
    coordinator: &OwnershipCoordinator,
) -> Result<(), RenewalFailure> {
    let mut updates = coordinator.subscribe_membership();
    let mut retry_at = None;
    loop {
        let expires_at = match &*updates.borrow_and_update() {
            MembershipUpdate::Confirmed(view) => Some(view.valid_until),
            MembershipUpdate::Unavailable { .. } => None,
        };
        tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => {
                return renewal_stop("membership_view", coordinator.is_draining());
            }
            _ = updates.changed() => (),
            _ = wait_until(expires_at) => {
                coordinator.expire_membership_view();
                retry_at.get_or_insert_with(Instant::now);
            }
            _ = coordinator.membership_refresh_requested() => {
                retry_at.get_or_insert_with(Instant::now);
            }
            _ = wait_until(retry_at) => {
                let refresh = coordinator.refresh_membership_view().await;
                let evidence = match renewal_refresh_receipt(refresh) {
                    RenewalRefreshReceipt::ObserveView => renewal_refresh_view(
                        matches!(*updates.borrow(), MembershipUpdate::Confirmed(_)),
                    ),
                    RenewalRefreshReceipt::ObserveDrain => MembershipRefresh::Stale {
                        draining: coordinator.is_draining(),
                    },
                    RenewalRefreshReceipt::Unavailable => MembershipRefresh::Unavailable,
                    RenewalRefreshReceipt::Failed(error) => MembershipRefresh::Failed(error),
                };
                retry_at = match membership_refresh_action(evidence) {
                    MembershipRefreshAction::ClearRetry => None,
                    MembershipRefreshAction::RetryAfterMs(delay) => {
                        Some(Instant::now() + Duration::from_millis(delay))
                    }
                    MembershipRefreshAction::Stop => return Ok(()),
                    MembershipRefreshAction::Stale => return Err(RenewalFailure {
                        phase: "membership_view", error: OwnershipError::Stale,
                    }),
                    MembershipRefreshAction::Fail(error) => return Err(RenewalFailure {
                        phase: "membership_view", error,
                    }),
                };
            }
        }
    }
}

/// Lifecycle operations hold 5s `ActiveOpLease`s (`ActiveOpLease::LEASE_DURATION`),
/// and `claim_operation` enters execution with as little as 2s remaining without
/// forcing an extra round-trip. Tick at 1s (matching the 1/5 lease ratio used for
/// 15s member heartbeats); idle ticks exit immediately without touching MongoDB.
const LIFECYCLE_RENEWAL_INTERVAL: Duration =
    ActiveOpLease::RENEWAL_INTERVAL;

// formal: core — Sample the original lifecycle cadence and finish through the proved drain gate. | manager_renewal::renewal_stop
async fn maintain_lifecycle_leases(
    coordinator: &OwnershipCoordinator,
) -> Result<(), RenewalFailure> {
    let mut ticks = tokio::time::interval_at(
        Instant::now() + LIFECYCLE_RENEWAL_INTERVAL,
        LIFECYCLE_RENEWAL_INTERVAL,
    );
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => {
                return renewal_stop("lifecycle_renewal", coordinator.is_draining());
            }
            _ = ticks.tick() => {
                if let Err(error) = coordinator
                    .renew_due_lifecycle_leases(Duration::from_secs(3))
                    .await
                {
                    tracing::warn!(%error, "Lifecycle lease renewal remains unconfirmed");
                }
            }
        }
    }
}

/// Evidence from opening or reading a membership stream under the stop signal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MembershipStreamEvidence<Stream, Event, Error> {
    Stopped,
    Opened(Result<Stream, Error>),
    Read(Result<Option<Event>, Error>),
}

/// The next effect selected by the membership stream observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MembershipStreamAction<Stream> {
    Stop,
    Poll(Stream),
    Refresh,
    RetryAfterMs(u64),
}

// Rule — Stop on the stop signal, poll the exact opened stream, refresh on an item, and retry after one second on open failure, read failure or closure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures membership_stream_action_result(evidence, result)))]
pub fn membership_stream_action<Stream, Event, Error>(
    evidence: MembershipStreamEvidence<Stream, Event, Error>,
) -> MembershipStreamAction<Stream> {
    match evidence {
        MembershipStreamEvidence::Stopped => MembershipStreamAction::Stop,
        MembershipStreamEvidence::Opened(Ok(stream)) => MembershipStreamAction::Poll(stream),
        MembershipStreamEvidence::Read(Ok(Some(_))) => MembershipStreamAction::Refresh,
        MembershipStreamEvidence::Opened(Err(_))
        | MembershipStreamEvidence::Read(Err(_) | Ok(None)) => {
            MembershipStreamAction::RetryAfterMs(1_000)
        }
    }
}

// formal: blocked — Keep the stop signal first and use membership_stream_action for the completed open or poll, including the exact delay before reopening. | manager_renewal::membership_stream_routes_every_observation
pub async fn watch_membership_changes<Open, Stream>(
    coordinator: Arc<OwnershipCoordinator>,
    mut open: impl FnMut() -> Open,
)
where
    Open: Future<Output = Result<Stream, OwnershipError>>,
    Stream: TryStream + Unpin,
{

    loop {
        let opened = tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => MembershipStreamEvidence::Stopped,
            result = open() => MembershipStreamEvidence::<_, (), _>::Opened(result),
        };
        let retry_ms = match membership_stream_action(opened) {
            MembershipStreamAction::Poll(mut stream) => loop {
                let poll = tokio::select! {
                    biased;
                    _ = coordinator.maintenance_stopped() => MembershipStreamEvidence::Stopped,
                    event = stream.try_next() => MembershipStreamEvidence::<(), _, _>::Read(event),
                };
                match membership_stream_action(poll) {
                    MembershipStreamAction::Refresh => coordinator.request_membership_refresh(),
                    MembershipStreamAction::RetryAfterMs(retry_ms) => break retry_ms,
                    MembershipStreamAction::Stop | MembershipStreamAction::Poll(()) => return,
                }
            },
            MembershipStreamAction::RetryAfterMs(retry_ms) => retry_ms,
            MembershipStreamAction::Stop | MembershipStreamAction::Refresh => return,
        };
        tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => return,
            _ = tokio::time::sleep(Duration::from_millis(retry_ms)) => (),
        }
    }
}

// formal: blocked — Join Tokio's deadline or keep an absent timer dormant. | manager_renewal::tests::membership_stream_reopens_after_one_second
async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "manager_renewal_tests.rs"]
mod tests;
