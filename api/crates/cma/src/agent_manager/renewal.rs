//! Renewal deadlines progress independently of retirement and receiver IO.
use super::*;
use cma_operation_runner::receiver_maintenance::{
    membership_refresh_action, MembershipRefresh, MembershipRefreshAction,
};
use layer2_core::agent_ownership::{
    Authority, MembershipUpdate, OwnershipError, HEARTBEAT_INTERVAL_MS, MEMBER_LEASE_MS,
};
use std::future::Future;

#[derive(Debug)]
struct RenewalFailure {
    phase: &'static str,
    error: OwnershipError,
}

pub(super) fn spawn(manager: &Arc<AgentManager>) -> tokio::task::JoinHandle<Result<(), ()>> {
    tracing::info!(
        parent: None,
        member_lease_ms = MEMBER_LEASE_MS,
        heartbeat_interval_ms = HEARTBEAT_INTERVAL_MS,
        "Agent Manager membership timing"
    );
    let weak = Arc::downgrade(manager);
    let dependency = crate::startup::Dependency::current();
    let coordinator = manager.coordinator.clone();
    let ownership = manager.ownership.clone();
    // Start at activation, when membership is first registered.
    tokio::spawn(async move {
        let watcher = ownership.map(|ownership| {
            tokio::spawn(watch_membership_changes(ownership, coordinator.clone()))
        });
        let work_manager = weak.clone();
        let result = run_observed(
            coordinator.clone(),
            move |candidates| {
                let weak = work_manager.clone();
                async move {
                    let manager = weak.upgrade().ok_or(OwnershipError::Stale)?;
                    manager.maintain_receivers(candidates).await
                }
            },
            |started| {
                if let Some(manager) = weak.upgrade() {
                    manager.confirm_ownership(started);
                    if let Some(dependency) = &dependency {
                        dependency.refresh_ownership_gate();
                    }
                }
            },
        )
        .await;
        if let Some(watcher) = watcher {
            watcher.abort();
        }
        let failed = result.is_err();
        if let (Some(manager), Err(failure)) = (weak.upgrade(), &result) {
            let expired = matches!(failure.phase, "ownership_maintenance" | "membership_view")
                && matches!(failure.error, OwnershipError::Stale)
                && coordinator.membership_expired();
            manager.failed_by_expiry.store(expired, Ordering::Release);
        }
        finish(&coordinator, result).await;
        if failed {
            Err(())
        } else {
            Ok(())
        }
    })
}

async fn finish(coordinator: &OwnershipCoordinator, result: Result<(), RenewalFailure>) {
    if let Err(failure) = result {
        // maintain() can wake failed() before returning its error. Shutdown may
        // already have begun draining by the time this result is handled.
        let during_drain = coordinator.is_draining();
        let error_kind = match &failure.error {
            OwnershipError::Stale => "stale",
            OwnershipError::IncompatibleProtocol => "incompatible_protocol",
            OwnershipError::Invalid(_) => "invalid",
            OwnershipError::Unavailable(_) => "unavailable",
        };
        tracing::error!(
            phase = failure.phase,
            scope = "process",
            error_kind,
            during_drain,
            "Agent Manager lost membership or ownership; restarting is required"
        );
        if !during_drain {
            coordinator.fail().await;
        }
    }
}

#[cfg(test)]
async fn run<F, Work>(coordinator: Arc<OwnershipCoordinator>, work: F) -> Result<(), RenewalFailure>
where
    F: FnMut(Vec<Arc<Authority>>) -> Work,
    Work: Future<Output = Result<(), OwnershipError>>,
{
    run_observed(coordinator, work, |_| {}).await
}

async fn run_observed<F, Work>(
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
    let renewing = async {
        let period = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
        // A store timeout can coincide with membership expiry. The supervisor
        // must report lost ownership once the local lease no longer permits work.
        let failure = |error| RenewalFailure {
            phase: "ownership_maintenance",
            error: match error {
                OwnershipError::Unavailable(_) if coordinator.membership_expired() => {
                    OwnershipError::Stale
                }
                error => error,
            },
        };
        if coordinator.contains_failures() {
            let mut next_at = Instant::now() + period;
            loop {
                tokio::select! {
                    biased;
                    _ = coordinator.maintenance_stopped() => {
                        if coordinator.is_draining() { return Ok(()); }
                        return Err(RenewalFailure { phase: "ownership_maintenance", error: OwnershipError::Stale });
                    }
                    _ = tokio::time::sleep_until(next_at) => (),
                }
                use layer2_core::agent_ownership::MaintenanceStep;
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
    };
    let housekeeping = async {
        let period = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
        let mut ticks = tokio::time::interval_at(Instant::now() + period, period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { break; },
                _ = ticks.tick(), if coordinator.contains_failures() => (),
            }
            if coordinator.is_draining() {
                break;
            }
            let candidates = changes.borrow_and_update().clone();
            work(candidates).await.map_err(|error| RenewalFailure {
                phase: "receiver_housekeeping",
                error,
            })?;
        }
        Ok(())
    };
    tokio::select! {
        biased;
        result = renewing => result,
        result = housekeeping => result,
        result = maintain_membership_view(&coordinator) => result,
        result = maintain_lifecycle_leases(&coordinator) => result,
    }
}

// formal: blocked — Tokio supplies the observed view, store result, drain state, and retry clock. | membership_refresh_and_peer_expiry_publish_between_heartbeats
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
                return if coordinator.is_draining() {
                    Ok(())
                } else {
                    Err(RenewalFailure { phase: "membership_view", error: OwnershipError::Stale })
                };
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
                let evidence = match refresh {
                    Ok(()) if matches!(*updates.borrow(), MembershipUpdate::Confirmed(_)) => {
                        MembershipRefresh::Confirmed
                    }
                    Ok(()) => MembershipRefresh::Unconfirmed,
                    Err(OwnershipError::Unavailable(_)) => MembershipRefresh::Unavailable,
                    Err(OwnershipError::Stale) => MembershipRefresh::Stale {
                        draining: coordinator.is_draining(),
                    },
                    Err(error @ (OwnershipError::Invalid(_) | OwnershipError::IncompatibleProtocol)) => {
                        MembershipRefresh::Failed(error)
                    }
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
    layer2_core::sandbox::lifecycle::ActiveOpLease::RENEWAL_INTERVAL;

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
                return if coordinator.is_draining() {
                    Ok(())
                } else {
                    Err(RenewalFailure { phase: "lifecycle_renewal", error: OwnershipError::Stale })
                };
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

async fn watch_membership_changes(
    ownership: Arc<crate::store::agent_ownership::MongoAgentOwnership>,
    coordinator: Arc<OwnershipCoordinator>,
) {
    use futures_util::TryStreamExt as _;

    loop {
        let stream = tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => return,
            result = ownership.watch_membership_transitions() => result,
        };
        if let Ok(mut stream) = stream {
            loop {
                let event = tokio::select! {
                    biased;
                    _ = coordinator.maintenance_stopped() => return,
                    event = stream.try_next() => event,
                };
                match event {
                    Ok(Some(_)) => coordinator.request_membership_refresh(),
                    Ok(None) | Err(_) => break,
                }
            }
        }
        tokio::select! {
            biased;
            _ = coordinator.maintenance_stopped() => return,
            _ = tokio::time::sleep(Duration::from_secs(1)) => (),
        }
    }
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests;
