//! Restart entry dispatch, rollback reservation, and explicit retry/error outcome mapping.
use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Agent;
use layer3_adapter::AdapterError;

use super::restart_custody::{
    bounded_retry_delay, classify_adapter_error, classify_store_error, CustodyStop, RestartCustody,
    RestartDisposition, DEADLINE_ROLLBACK_WAKE_MS, DEFAULT_TRANSIENT_RETRY_MS,
};
use super::restart_spans::{RestartTerminal, RestartTrace};
use super::support::constructed;
use super::AgentWorker;
use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome, RollbackCause};

pub(super) fn fallback_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

pub(super) fn finish_stop(
    stop: CustodyStop,
    trace: &RestartTrace,
    initial_expiry_ms: i64,
    deadline_at_ms: i64,
) -> Outcome {
    let remaining = deadline_at_ms.saturating_sub(stop.now_ms());
    match stop {
        CustodyStop::CustodyLost {
            reason,
            old_expiry_ms,
            ..
        } => {
            trace.terminal(RestartTerminal {
                outcome: "cancelled",
                reason,
                old_expiry_ms: initial_expiry_ms,
                new_expiry_ms: old_expiry_ms,
                remaining_deadline_ms: remaining,
                cancelled: true,
                next_wake_ms: None,
            });
            if reason == "authority_revoked" {
                Outcome::Superseded
            } else {
                Outcome::StaleFence
            }
        }
        CustodyStop::LeaseExpired { old_expiry_ms, .. }
        | CustodyStop::OpenTimeout { old_expiry_ms, .. } => {
            let reason = stop.reason();
            let delay = bounded_retry_delay(DEFAULT_TRANSIENT_RETRY_MS, remaining);
            let next_wake_ms = Some(delay.as_millis().min(u128::from(u64::MAX)) as u64);
            trace.terminal(RestartTerminal {
                outcome: "retry",
                reason,
                old_expiry_ms: initial_expiry_ms,
                new_expiry_ms: old_expiry_ms,
                remaining_deadline_ms: remaining,
                cancelled: true,
                next_wake_ms,
            });
            Outcome::Retry { reason, delay }
        }
        CustodyStop::DeadlineExceeded { old_expiry_ms, .. } => {
            let delay = Duration::from_millis(DEADLINE_ROLLBACK_WAKE_MS);
            trace.terminal(RestartTerminal {
                outcome: "retry",
                reason: "deadline_exceeded",
                old_expiry_ms: initial_expiry_ms,
                new_expiry_ms: old_expiry_ms,
                remaining_deadline_ms: 0,
                cancelled: true,
                next_wake_ms: Some(DEADLINE_ROLLBACK_WAKE_MS),
            });
            Outcome::Retry {
                reason: "deadline_exceeded",
                delay,
            }
        }
    }
}

impl AgentWorker {
    pub(super) async fn run_claimed_restart(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<Outcome, ExecError> {
        let epoch = Some(owner_epoch);
        if lease.phase == OpExecPhase::FencingRollback {
            return constructed(|| self.run_scoped_restart_rollback(store, agent, lease, epoch))
                .await
                .map_err(Into::into);
        }
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(ExecError::InvalidDeadline)?;
        if now_ms >= lease.deadline_at_ms {
            let trace = RestartTrace::new(agent, lease, epoch, "restart_agent");
            return self
                .reserve_restart_rollback(
                    store,
                    agent,
                    lease,
                    RollbackCause::Deadline,
                    &trace,
                    lease.lease_until_ms,
                    now_ms,
                    true,
                    "deadline_exceeded",
                )
                .await
                .map_err(Into::into);
        }
        constructed(|| self.run_scoped_restart(store, agent, lease, epoch))
            .await
            .map_err(Into::into)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn reserve_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
        trace: &RestartTrace,
        initial_expiry_ms: i64,
        now_ms: i64,
        cancelled: bool,
        reason: &'static str,
    ) -> Result<Outcome, SandboxStoreError> {
        let remaining = lease.deadline_at_ms.saturating_sub(now_ms);
        match store
            .reserve_scoped_restart_rollback(agent, lease, Some(cause))
            .await
        {
            Ok(TransitionOutcome::Applied) => {
                let outcome = if cause == RollbackCause::Deadline {
                    "deadline_rollback"
                } else {
                    "identity_refused"
                };
                trace.terminal(RestartTerminal {
                    outcome,
                    reason,
                    old_expiry_ms: initial_expiry_ms,
                    new_expiry_ms: lease.lease_until_ms,
                    remaining_deadline_ms: remaining,
                    cancelled,
                    next_wake_ms: None,
                });
                Ok(Outcome::AwaitingQuiescence)
            }
            Ok(TransitionOutcome::StaleFence) => {
                trace.terminal(RestartTerminal {
                    outcome: "stale_fence",
                    reason,
                    old_expiry_ms: initial_expiry_ms,
                    new_expiry_ms: lease.lease_until_ms,
                    remaining_deadline_ms: remaining,
                    cancelled,
                    next_wake_ms: None,
                });
                Ok(Outcome::StaleFence)
            }
            Ok(TransitionOutcome::Superseded) if cause == RollbackCause::Deadline => {
                let delay = Duration::from_millis(DEADLINE_ROLLBACK_WAKE_MS);
                trace.terminal(RestartTerminal {
                    outcome: "retry",
                    reason: "deadline_exceeded",
                    old_expiry_ms: initial_expiry_ms,
                    new_expiry_ms: lease.lease_until_ms,
                    remaining_deadline_ms: 0,
                    cancelled,
                    next_wake_ms: Some(DEADLINE_ROLLBACK_WAKE_MS),
                });
                Ok(Outcome::Retry {
                    reason: "deadline_exceeded",
                    delay,
                })
            }
            Ok(TransitionOutcome::Superseded) => {
                trace.terminal(RestartTerminal {
                    outcome: "superseded",
                    reason,
                    old_expiry_ms: initial_expiry_ms,
                    new_expiry_ms: lease.lease_until_ms,
                    remaining_deadline_ms: remaining,
                    cancelled,
                    next_wake_ms: None,
                });
                Ok(Outcome::Superseded)
            }
            Err(error) => {
                let (outcome, err_reason) = classify_store_error(&error);
                trace.terminal(RestartTerminal {
                    outcome,
                    reason: err_reason,
                    old_expiry_ms: initial_expiry_ms,
                    new_expiry_ms: lease.lease_until_ms,
                    remaining_deadline_ms: remaining,
                    cancelled,
                    next_wake_ms: None,
                });
                Err(error)
            }
        }
    }

    pub(super) async fn handle_custody_stop(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        custody: &RestartCustody,
        trace: &RestartTrace,
        stop: CustodyStop,
    ) -> Result<Outcome, SandboxStoreError> {
        let latest = custody.latest_lease();
        if let CustodyStop::DeadlineExceeded { now_ms, .. } = stop {
            return self
                .reserve_restart_rollback(
                    store,
                    agent,
                    &latest,
                    RollbackCause::Deadline,
                    trace,
                    custody.initial_expiry_ms(),
                    now_ms,
                    true,
                    "deadline_exceeded",
                )
                .await;
        }
        Ok(finish_stop(
            stop,
            trace,
            custody.initial_expiry_ms(),
            latest.deadline_at_ms,
        ))
    }

    pub(super) async fn handle_effect_error(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        custody: &RestartCustody,
        trace: &RestartTrace,
        error: &AdapterError,
    ) -> Result<Outcome, SandboxStoreError> {
        let remaining = custody.remaining_deadline_ms();
        let current_expiry = custody.latest_lease().lease_until_ms;
        match classify_adapter_error(error, remaining) {
            RestartDisposition::StaleFence { reason } => {
                trace.terminal(RestartTerminal {
                    outcome: "stale_fence",
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry,
                    remaining_deadline_ms: remaining,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Ok(Outcome::StaleFence)
            }
            RestartDisposition::Superseded { reason } => {
                trace.terminal(RestartTerminal {
                    outcome: "superseded",
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry,
                    remaining_deadline_ms: remaining,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Ok(Outcome::Superseded)
            }
            RestartDisposition::IdentityRefused { reason } => {
                let live = match custody.verify_live() {
                    Ok(live) => live,
                    Err(stop) => {
                        return self
                            .handle_custody_stop(store, agent, custody, trace, stop)
                            .await;
                    }
                };
                self.reserve_restart_rollback(
                    store,
                    agent,
                    &live,
                    RollbackCause::EffectRefused,
                    trace,
                    custody.initial_expiry_ms(),
                    custody.now_ms(),
                    false,
                    reason,
                )
                .await
            }
            RestartDisposition::Retry { reason, delay } => {
                if let Err(stop @ CustodyStop::DeadlineExceeded { .. }) = custody.verify_live() {
                    return self
                        .handle_custody_stop(store, agent, custody, trace, stop)
                        .await;
                }
                let next_wake_ms = Some(delay.as_millis().min(u128::from(u64::MAX)) as u64);
                trace.terminal(RestartTerminal {
                    outcome: "retry",
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry,
                    remaining_deadline_ms: remaining,
                    cancelled: false,
                    next_wake_ms,
                });
                Ok(Outcome::Retry { reason, delay })
            }
        }
    }

    pub(super) async fn finish_restart_ready_publication(
        &self,
        attachment: &crate::sandbox::live_agents::LiveAgentAttachment,
        state: Result<TransitionOutcome, SandboxStoreError>,
        commit_started: tokio::time::Instant,
        custody: &RestartCustody,
        trace: &RestartTrace,
    ) -> Result<Outcome, SandboxStoreError> {
        use super::restart_spans::elapsed_ms;
        let current_expiry_ms = custody.latest_lease().lease_until_ms;
        let remaining_deadline_ms = custody.remaining_deadline_ms();
        let outcome = match state {
            Ok(TransitionOutcome::Applied) => {
                trace.phase_ok("ready_cas_commit", elapsed_ms(commit_started));
                let activate_started = tokio::time::Instant::now();
                if self
                    .dependencies
                    .registry
                    .publish_and_activate(attachment)
                    .is_err()
                {
                    let recovery_started = tokio::time::Instant::now();
                    self.dependencies
                        .registry
                        .recover_lost_publication(attachment)
                        .await;
                    trace.phase_result(
                        "lost_publication_recovery",
                        elapsed_ms(recovery_started),
                        "recovered",
                        Some("publication_lost"),
                    );
                } else {
                    trace.phase_ok("registry_activate", elapsed_ms(activate_started));
                }
                trace.terminal(RestartTerminal {
                    outcome: "published",
                    reason: "published",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry_ms,
                    remaining_deadline_ms,
                    cancelled: false,
                    next_wake_ms: None,
                });
                return Ok(Outcome::Published);
            }
            Ok(TransitionOutcome::StaleFence) => {
                trace.phase_result(
                    "ready_cas_commit",
                    elapsed_ms(commit_started),
                    "stale_fence",
                    Some("stale_fence"),
                );
                trace.terminal(RestartTerminal {
                    outcome: "stale_fence",
                    reason: "stale_fence",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry_ms,
                    remaining_deadline_ms,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Ok(Outcome::StaleFence)
            }
            Ok(TransitionOutcome::Superseded) => {
                trace.phase_result(
                    "ready_cas_commit",
                    elapsed_ms(commit_started),
                    "superseded",
                    Some("superseded"),
                );
                trace.terminal(RestartTerminal {
                    outcome: "superseded",
                    reason: "superseded",
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry_ms,
                    remaining_deadline_ms,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Ok(Outcome::Superseded)
            }
            Err(error) => {
                let (outcome, reason) = classify_store_error(&error);
                trace.phase_result(
                    "ready_cas_commit",
                    elapsed_ms(commit_started),
                    outcome,
                    Some(reason),
                );
                trace.terminal(RestartTerminal {
                    outcome,
                    reason,
                    old_expiry_ms: custody.initial_expiry_ms(),
                    new_expiry_ms: current_expiry_ms,
                    remaining_deadline_ms,
                    cancelled: false,
                    next_wake_ms: None,
                });
                Err(error)
            }
        };
        self.dependencies.registry.rollback(attachment);
        outcome
    }
}
