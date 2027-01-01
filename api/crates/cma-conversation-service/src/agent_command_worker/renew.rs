//! Fail-closed lease renewal for an in-flight command execution.
//!
//! Tracks a conservative lower bound on the server's lease expiry from
//! monotonic instants captured before each claim or renewal call. Transient
//! store outages and timeouts retry within the confirmed lease window and
//! abort strictly before the server lease can expire; definitive claim errors
//! abort immediately.

use std::time::{Duration, SystemTime};

use tokio::time::Instant;

use super::lease_attempt::{
    lease_attempt_budget, lease_reply_action, lease_retry_warning, LeaseAttemptBudget, LeaseReply,
    LeaseReplyAction, LeaseTransientReason,
};
use super::renew_plan::{completed_renewal, scheduled_renewal, RenewalDeadline, RenewalUpdate};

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
    // formal: no decision — Put the safety deadline before the end of the lease.
    fn from_started(lease_started_at: Instant) -> Self {
        let abort_at = lease_started_at + LEASE_LIFETIME.saturating_sub(RENEW_SAFETY_MARGIN);
        Self { abort_at }
    }

    // formal: core — Renew after the nominal interval, or at the safety deadline when that comes first. | Tokio clock | Project both instants into an exact duration and carry out the selected deadline. | agent_command_worker::renew_plan::scheduled_renewal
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
    // formal: core — Extend the confirmed window by a renewal that was answered in time. | Tokio clock | Read the cutoff at the answer and install only the exact extended deadline. | agent_command_worker::renew_plan::completed_renewal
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

// formal: core — Say whether the safety deadline of a claim has come before its command runs. | Tokio clock | Project both instants into the remaining time. | agent_command_worker::lease_attempt::lease_attempt_budget
pub(super) fn claim_expired(claim_started_at: Instant) -> bool {
    let window = LeaseWindow::from_started(claim_started_at);
    let remaining = window.abort_at.saturating_duration_since(Instant::now());
    lease_attempt_budget(remaining.as_nanos(), RENEW_BOUND.as_nanos())
        == LeaseAttemptBudget::Expired
}

// formal: no decision — Log an attempt that did not start.
pub(super) fn log_abort_before_execute(claim: &CommandClaim) {
    tracing::warn!(
        event = "command_lease_renew",
        command_id = %claim.command_id,
        agent_id = %claim.agent_id,
        outcome = "abort_before_execute",
        "Command lease reached safety margin before execution started; aborting attempt"
    );
}

// formal: no decision — Log the end of an attempt at the safety deadline.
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

// formal: no decision — Log a renewal that came too late.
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

// formal: no decision — Log the recovery of a renewal.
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

// formal: core — Log a renewal that is tried again. | Diagnostic event | The first failure is a warning, and later ones are details. | agent_command_worker::lease_attempt::lease_retry_warning
fn log_transient_retry(
    claim: &CommandClaim,
    reason: &'static str,
    failures: u32,
    remaining_ms: u64,
) {
    if lease_retry_warning(failures) {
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

// formal: no decision — Log a renewal that was refused.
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

// formal: core — Renew the claim until its safety deadline or a refusal ends the attempt. | AgentCommandWorkerStore and Tokio clock | Start no renewal at the deadline and limit each one to the remaining time. Return means that the lease is lost. Also decided by agent_command_worker::lease_attempt::lease_attempt_budget. | agent_command_worker::lease_attempt::lease_reply_action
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
        if next_attempt_at > now {
            tokio::time::sleep_until(next_attempt_at.min(window.abort_at)).await;
        }
        let attempt_started = Instant::now();
        let remaining = window.abort_at.saturating_duration_since(attempt_started);
        let attempt_timeout =
            match lease_attempt_budget(remaining.as_nanos(), RENEW_BOUND.as_nanos()) {
                LeaseAttemptBudget::Expired => {
                    log_abort_before_expiry(claim, None, consecutive_failures);
                    return;
                }
                LeaseAttemptBudget::Remaining => remaining,
                LeaseAttemptBudget::Configured => RENEW_BOUND,
            };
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

        let observed = match renewed {
            Ok(Ok(())) => LeaseReply::Confirmed,
            Err(_) => LeaseReply::Transient(LeaseTransientReason::Timeout),
            Ok(Err(CommandLedgerError::Unavailable)) => {
                LeaseReply::Transient(LeaseTransientReason::Unavailable)
            }
            Ok(Err(error)) => LeaseReply::Refused(error),
        };
        match lease_reply_action(observed, consecutive_failures) {
            LeaseReplyAction::ReadConfirmedClock => {
                let completed_at = Instant::now();
                if !window.record_renewal(attempt_started, completed_at) {
                    log_expired_during_renew(claim, consecutive_failures);
                    return;
                }
                if consecutive_failures > 0 {
                    log_recovered(claim, consecutive_failures);
                    consecutive_failures = 0;
                }
                next_attempt_at = window.next_scheduled_renew(attempt_started);
            }
            LeaseReplyAction::Retry { reason, failures } => {
                consecutive_failures = failures;
                let failed_at = Instant::now();
                let reason = match reason {
                    LeaseTransientReason::Timeout => "timeout",
                    LeaseTransientReason::Unavailable => "unavailable",
                };
                let remaining = window.abort_at.saturating_duration_since(failed_at);
                if lease_attempt_budget(remaining.as_nanos(), RENEW_BOUND.as_nanos())
                    == LeaseAttemptBudget::Expired
                {
                    log_abort_before_expiry(claim, Some(reason), consecutive_failures);
                    return;
                }
                let remaining_ms = remaining.as_millis() as u64;
                log_transient_retry(claim, reason, consecutive_failures, remaining_ms);
                next_attempt_at = (failed_at + RENEW_RETRY_INTERVAL).min(window.abort_at);
            }
            LeaseReplyAction::Abort(error) => {
                log_definitive_abort(claim, error.code(), consecutive_failures);
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "renew_cutoff_tests.rs"]
mod renew_cutoff_tests;
#[cfg(test)]
#[path = "renew_tests.rs"]
mod renew_tests;
