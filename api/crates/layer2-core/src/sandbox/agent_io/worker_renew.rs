//! Fail-closed lease renewal for an in-flight command execution.
//!
//! Tracks a conservative lower bound on the server's lease expiry from
//! monotonic instants captured before each claim or renewal call. Transient
//! store outages and timeouts retry within the confirmed lease window and
//! abort strictly before the server lease can expire; definitive claim errors
//! abort immediately.

use std::time::{Duration, SystemTime};

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_renew_retry, turn_renew_schedule, turn_renew_step, RenewReply, RenewRetry, RenewStep,
    RenewalAction, RenewalObservation,
};
use tokio::time::Instant;

use super::super::worker_renew_plan::{
    completed_renewal, scheduled_renewal, RenewalDeadline, RenewalUpdate,
};

use super::{
    rfc3339_at, AgentCommandWorkerStore, CommandClaim, CommandLedgerError, LEASE_LIFETIME,
};

pub(super) const RENEW_INTERVAL: Duration = Duration::from_secs(10);
pub(super) const RENEW_BOUND: Duration = Duration::from_secs(5);
pub(super) const RENEW_SAFETY_MARGIN: Duration = Duration::from_secs(3);
pub(super) const RENEW_RETRY_INTERVAL: Duration = Duration::from_secs(1);

const _: () = {
    assert!(LEASE_LIFETIME.as_secs() > RENEW_SAFETY_MARGIN.as_secs());
    assert!(RENEW_INTERVAL.as_secs() < LEASE_LIFETIME.as_secs() - RENEW_SAFETY_MARGIN.as_secs());
};

#[derive(Debug, Clone, Copy)]
struct LeaseWindow {
    abort_at: Instant,
}

impl LeaseWindow {
    fn from_started(lease_started_at: Instant) -> Self {
        let abort_at = lease_started_at + LEASE_LIFETIME.saturating_sub(RENEW_SAFETY_MARGIN);
        Self { abort_at }
    }

    // formal: open — Project Tokio Instant into an exact duration and carry out the selected deadline. | worker_renew_plan::scheduled_renewal
    fn next_scheduled_renew(self, lease_started_at: Instant) -> Instant {
        let scheduled = lease_started_at + RENEW_INTERVAL;
        let remaining = self.abort_at.saturating_duration_since(lease_started_at);
        match scheduled_renewal(remaining.as_nanos(), RENEW_INTERVAL.as_nanos()) {
            RenewalDeadline::Scheduled => scheduled,
            RenewalDeadline::ConfirmedSafetyDeadline => self.abort_at,
        }
    }

    /// Advance the conservative window after a confirmed renewal started at
    /// `attempt_started`. Fails closed if the previous safety deadline already
    /// elapsed before the reply arrived or the refreshed safety deadline passed.
    // formal: open — Observe the Tokio Instant cutoff and install only the exact extended deadline. | worker_renew_plan::completed_renewal
    fn record_renewal(&mut self, attempt_started: Instant, completed_at: Instant) -> bool {
        let confirmed = self.abort_at.saturating_duration_since(completed_at);
        if confirmed.is_zero() {
            return false;
        }
        let next = Self::from_started(attempt_started);
        let renewed = next.abort_at.saturating_duration_since(completed_at);
        match completed_renewal(confirmed.as_nanos(), renewed.as_nanos()) {
            RenewalUpdate::Expired => false,
            RenewalUpdate::Keep => true,
            RenewalUpdate::Extend => {
                self.abort_at = next.abort_at;
                true
            }
        }
    }
}

pub(super) fn abort_deadline(claim_started_at: Instant) -> Instant {
    LeaseWindow::from_started(claim_started_at).abort_at
}

pub(super) fn log_abort_before_execute(claim: &CommandClaim) {
    tracing::warn!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "abort_before_execute",
        "Command lease reached safety margin before execution started; aborting attempt"
    );
}

fn log_abort_before_expiry(claim: &CommandClaim, reason: Option<&'static str>, failures: u32) {
    tracing::warn!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "abort_before_expiry",
        reason = reason.unwrap_or("safety_margin_reached"),
        consecutive_failures = failures,
        remaining_ms = 0_u64,
        "Command lease renewal exhausted safety window; aborting execution"
    );
}

fn log_expired_during_renew(claim: &CommandClaim, failures: u32) {
    tracing::warn!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "expired_during_renew",
        consecutive_failures = failures,
        "Command lease renewal completed too late to preserve safety margin"
    );
}

fn log_recovered(claim: &CommandClaim, failures: u32) {
    tracing::info!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "recovered",
        recovered_after_failures = failures,
        "Command lease renewal recovered within confirmed lease"
    );
}

fn log_transient_retry(
    claim: &CommandClaim,
    reason: &'static str,
    failures: u32,
    remaining_ms: u64,
) {
    if failures == 1 {
        tracing::warn!(
            event = "command_lease_renew",
            command_id = %claim.command_id,
            agent_id = %claim.agent_id,
            outcome = "transient_retry",
            reason,
            consecutive_failures = failures,
            remaining_ms,
            "Command lease renewal failed transiently; retrying within confirmed lease"
        );
    } else {
        tracing::debug!(
            event = "command_lease_renew",
            command_id = %claim.command_id,
            agent_id = %claim.agent_id,
            outcome = "transient_retry",
            reason,
            consecutive_failures = failures,
            remaining_ms,
            "Command lease renewal retry remains within confirmed lease"
        );
    }
}

fn log_definitive_abort(claim: &CommandClaim, error_code: &'static str, failures: u32) {
    tracing::warn!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "definitive_abort",
        error_code,
        consecutive_failures = failures,
        "Command lease renewal rejected; aborting execution immediately"
    );
}

// formal: blocked — Sleep to the next attempt or confirmed cutoff, then renew only under live custody. | Tokio time, wall-clock lease and asynchronous ledger | turn_renew_schedule, turn_renew_step and turn_renew_retry select wakeup, result and retry. The Tokio LeaseWindow boundary uses the original attempt anchor. Companion cases cover transient_renew_timeout_retries_after_backoff_and_recovers, delayed_positive_ack_polled_with_elapsed_timeout_after_cutoff_aborts_execution and slow_successful_renew_extends_lease_from_attempt_start_not_completion. | sandbox::agent_io::worker::renew::renew_tests::transient_unavailable_renew_errors_preserve_inflight_execution_and_extend_lease
pub(super) async fn maintain_claim_lease(
    store: &dyn AgentCommandWorkerStore,
    claim: &CommandClaim,
    claim_started_at: Instant,
) {
    let mut window = LeaseWindow::from_started(claim_started_at);
    let mut next_attempt_at = window.next_scheduled_renew(claim_started_at);
    let mut consecutive_failures: u32 = 0;

    loop {
        let now = Instant::now();
        let wake = RenewalObservation::Wake {
            scheduled: next_attempt_at.saturating_duration_since(now).as_nanos(),
            remaining: window.abort_at.saturating_duration_since(now).as_nanos(),
        };
        match turn_renew_schedule(wake) {
            RenewalAction::SleepUntilScheduled => tokio::time::sleep_until(next_attempt_at).await,
            RenewalAction::SleepUntilCutoff => tokio::time::sleep_until(window.abort_at).await,
            RenewalAction::Poll => {}
            _ => return,
        }
        let attempt_started = Instant::now();
        let remaining = window.abort_at.saturating_duration_since(attempt_started);
        let timeout = turn_renew_step(remaining.as_nanos(), RENEW_BOUND.as_nanos(), None);
        let RenewStep::Attempt(nanos) = timeout else {
            log_abort_before_expiry(claim, None, consecutive_failures);
            return;
        };
        // The plan is bounded by RENEW_BOUND, five seconds.
        let attempt_timeout = Duration::from_nanos(nanos as u64);
        let wall_now = SystemTime::now();
        let renewed = tokio::time::timeout(
            attempt_timeout,
            store.renew_command_claim(
                claim,
                rfc3339_at(wall_now),
                rfc3339_at(wall_now + LEASE_LIFETIME),
            ),
        )
        .await;

        let reply = match &renewed {
            Ok(Ok(())) => RenewReply::Confirmed,
            Err(_) => RenewReply::TimedOut,
            Ok(Err(CommandLedgerError::Unavailable)) => RenewReply::Unavailable,
            Ok(Err(_)) => RenewReply::Refused,
        };
        match turn_renew_step(remaining.as_nanos(), RENEW_BOUND.as_nanos(), Some(reply)) {
            RenewStep::ReadConfirmation => {
                let completed_at = Instant::now();
                if !window.record_renewal(attempt_started, completed_at) {
                    log_expired_during_renew(claim, consecutive_failures);
                    return;
                }
                let confirmed = RenewalObservation::Confirmed { failures: consecutive_failures };
                if let RenewalAction::Recovered(failures) = turn_renew_schedule(confirmed) {
                    log_recovered(claim, failures);
                    consecutive_failures = 0;
                }
                next_attempt_at = window.next_scheduled_renew(attempt_started);
            }
            RenewStep::ReadFailureTime => {
                let failed_at = Instant::now();
                let reason = match turn_renew_schedule(RenewalObservation::Transient { reply }) {
                    RenewalAction::Timeout => "timeout",
                    RenewalAction::Unavailable => "unavailable",
                    _ => return,
                };
                let remaining = window.abort_at.saturating_duration_since(failed_at);
                match turn_renew_retry(
                    remaining.as_nanos(),
                    RENEW_RETRY_INTERVAL.as_nanos(),
                    consecutive_failures,
                ) {
                    RenewRetry::Stop(failures) => {
                        log_abort_before_expiry(claim, Some(reason), failures);
                        return;
                    }
                    RenewRetry::Wait { failures, nanos } => {
                        consecutive_failures = failures;
                        log_transient_retry(claim, reason, failures, remaining.as_millis() as u64);
                        next_attempt_at = failed_at + Duration::from_nanos(nanos as u64);
                    }
                }
            }
            RenewStep::ClaimLost => {
                if let Ok(Err(error)) = renewed {
                    log_definitive_abort(claim, error.code(), consecutive_failures);
                }
                return;
            }
            RenewStep::Stop | RenewStep::Attempt(_) => return,
        }
    }
}

#[cfg(test)]
#[path = "worker_renew_cutoff_tests.rs"]
mod renew_cutoff_tests;
#[cfg(test)]
#[path = "worker_renew_tests.rs"]
mod renew_tests;
