//! Drain and failure-revocation transitions for a process-local ownership coordinator.

use super::MaintenancePolicy;
use cma_sandbox_domain::ownership::OwnershipError;
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("coordinator_lifecycle_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    Serving,
    Draining,
    Failed,
}

// Rule — Stop admission publishes Draining once, only from Serving. An already draining or failed process sends no phase change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_stop_result(phase, result)))]
pub fn lifecycle_stop_admission(phase: Lifecycle) -> Option<Lifecycle> {
    match phase {
        Lifecycle::Serving => Some(Lifecycle::Draining),
        Lifecycle::Draining | Lifecycle::Failed => None,
    }
}

// Rule — Containment requests immediate retained-authority revocation with the fixed drain reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_admission_revocation_result(contains_failures, result)))]
pub fn stop_admission_revocation(contains_failures: bool) -> Option<&'static str> {
    if contains_failures {
        Some("manager_drain")
    } else {
        None
    }
}

/// The watched flags and member deadline lock shared by ownership operations.
pub struct LifecycleSignals<'a> {
    pub member_deadline: &'a Mutex<Instant>,
    pub draining: &'a AtomicBool,
    pub failed: &'a watch::Sender<bool>,
    pub lifecycle: &'a watch::Sender<Lifecycle>,
}

/// The existing membership and local authority effects for a coordinator.
pub trait LifecyclePort: Sync {
    type Authority: Send + Sync;

    fn withdraw_membership(&self);
    fn contains_failures(&self) -> bool;
    fn prepare_drain(
        &self,
        until: Instant,
    ) -> impl Future<Output = Result<(), OwnershipError>> + Send;
    fn owned(&self) -> impl Future<Output = Vec<Arc<Self::Authority>>> + Send;
    fn revoke_authority(&self, authority: &Self::Authority, reason: &'static str);
    fn revoke_retained(&self, reason: &'static str);
}

impl LifecycleSignals<'_> {
    // formal: blocked — Apply lifecycle_stop_admission to the Tokio watch under the member lock, then apply stop_admission_revocation after unlock. | lifecycle_transition::drain_and_failure_preserve_watch_and_revocation_order
    pub fn stop_admission(&self, port: &impl LifecyclePort) {
        {
            let _deadline = self.member_deadline.lock().unwrap();
            self.draining.store(true, Ordering::Release);
            port.withdraw_membership();
            self.lifecycle.send_if_modified(|state| {
                let Some(next) = lifecycle_stop_admission(*state) else {
                    return false;
                };
                *state = next;
                true
            });
        }
        if let Some(reason) = stop_admission_revocation(port.contains_failures()) {
            port.revoke_retained(reason);
        }
    }

    // formal: blocked — Await drain admission and the exact owned set, applying lifecycle_drain_admission to decide whether failure must be published first. | lifecycle_transition::drain_and_failure_preserve_watch_and_revocation_order
    pub async fn begin_drain<P: LifecyclePort>(&self, port: &P) -> Vec<Arc<P::Authority>> {
        let outcome = port
            .prepare_drain(Instant::now() + Duration::from_secs(23))
            .await;
        if lifecycle_drain_admission(&outcome) == DrainAdmission::FailBeforeDrain {
            self.fail(port);
        }
        let owned = port.owned().await;
        for authority in &owned {
            port.revoke_authority(authority, "manager_drain");
        }
        owned
    }

    // formal: no decision — Publish the requested failure under the member lock, withdraw membership, then revoke the retained authorities.
    pub fn fail(&self, port: &impl LifecyclePort) {
        {
            let _deadline = self.member_deadline.lock().unwrap();
            self.failed.send_replace(true);
            self.lifecycle.send_replace(Lifecycle::Failed);
            port.withdraw_membership();
        }
        port.revoke_retained("manager_failure");
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainAdmission {
    Proceed,
    FailBeforeDrain,
}

// Rule — A failed drain admission publishes failure before local drain revocation; successful admission goes straight to local drain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_drain_admission_result(outcome, result)))]
pub fn lifecycle_drain_admission(outcome: &Result<(), OwnershipError>) -> DrainAdmission {
    match outcome {
        Ok(()) => DrainAdmission::Proceed,
        Err(_) => DrainAdmission::FailBeforeDrain,
    }
}


// Rule — Only acquisition polling without existing local authority may confirm a late grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures late_grant_read_result(polling, authority, result)))]
pub fn late_grant_read_needed<A>(polling: bool, authority: &Option<A>) -> bool {
    polling && authority.is_none()
}

// Rule — Preserve the first error unless it is unavailable and a stronger error arrives.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_error_result(current, next, result)))]
pub fn retain_custody_error(
    current: Option<OwnershipError>,
    next: OwnershipError,
) -> OwnershipError {
    match current {
        None => next,
        Some(OwnershipError::Unavailable(_)) if !matches!(next, OwnershipError::Unavailable(_)) => {
            next
        }
        Some(previous) => previous,
    }
}

/// Polling leaves busy acquisitions alone. Drain observes all remaining acquisitions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AcquisitionFinishMode {
    Poll,
    Drain,
}

// Rule — Only a full drain reads the remaining stopped acquisitions after settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_finish_mode_result(skip_busy_agents, result)))]
pub fn acquisition_finish_mode(skip_busy_agents: bool) -> AcquisitionFinishMode {
    if skip_busy_agents {
        AcquisitionFinishMode::Poll
    } else {
        AcquisitionFinishMode::Drain
    }
}

/// Final result of joining the outstanding acquisition attempts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AcquisitionFinish<E> {
    Complete,
    Failed(E),
    Unresolved,
}

// Rule — Retain an observed error. Only a full drain with remaining acquisitions and no prior error is unresolved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_finish_result(mode, remaining, error, result)))]
pub fn acquisition_finish<E>(
    mode: AcquisitionFinishMode,
    remaining: bool,
    error: Option<E>,
) -> AcquisitionFinish<E> {
    match error {
        Some(error) => AcquisitionFinish::Failed(error),
        None if matches!(mode, AcquisitionFinishMode::Drain) && remaining => {
            AcquisitionFinish::Unresolved
        }
        None => AcquisitionFinish::Complete,
    }
}

/// Registration states that determine how far drain must proceed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DrainRegistration {
    WaitForActivation,
    CompleteUnregistered,
    Continue,
}

// Rule — An unregistered process must first synchronize with activation. A retained registration then proves no heartbeat is needed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_registration_result(registered, observed, result)))]
pub fn drain_registration<R>(
    registered: bool,
    observed: Option<&Option<R>>,
) -> DrainRegistration {
    match (registered, observed) {
        (false, None) => DrainRegistration::WaitForActivation,
        (false, Some(registration)) if registration.is_some() => {
            DrainRegistration::CompleteUnregistered
        }
        _ => DrainRegistration::Continue,
    }
}

// Rule — Legacy drain serializes with normal maintenance. Contained failures bypass that lock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_maintenance_result(policy, result)))]
pub fn drain_uses_maintenance_lock(policy: MaintenancePolicy) -> bool {
    matches!(policy, MaintenancePolicy::Legacy)
}

/// The exact action after attempting the durable draining heartbeat.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DrainMembership<M> {
    Confirm(M),
    ReadMembership,
    Refuse(OwnershipError),
}

// Rule — Verify the exact successful heartbeat. Only an unavailable heartbeat permits a fresh membership read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_membership_result(observed, result)))]
pub fn drain_membership<M>(observed: Result<M, OwnershipError>) -> DrainMembership<M> {
    match observed {
        Ok(membership) => DrainMembership::Confirm(membership),
        Err(OwnershipError::Unavailable(_)) => DrainMembership::ReadMembership,
        Err(error) => DrainMembership::Refuse(error),
    }
}
