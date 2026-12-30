//! Shared worker classification and confirmed-publication telemetry.
use layer2_core::sandbox::work_retry::{
    WorkRetryClass, WorkRetryDecision, WorkRetryFailure, WORK_RETRY_PROBE_INTERVAL,
};
use layer2_core::sandbox::{Agent, AgentStatus};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::{rfc3339_at, seconds_from_rfc3339};
use std::time::SystemTime;

// formal: core — Project the stopping/deleting variants through the proved maintenance classification | retry_rules::agent_maintenance
pub const fn agent_class(status: AgentStatus) -> WorkRetryClass {
    if crate::retry_rules::agent_maintenance(
        matches!(status, AgentStatus::Stopping),
        matches!(status, AgentStatus::Deleting),
    ) {
        WorkRetryClass::Maintenance
    } else {
        WorkRetryClass::Interactive
    }
}

// formal: core — Project the provisioning/reviving variants through the proved interactive classification | retry_rules::sandbox_interactive
pub fn sandbox_class(sandbox: &Sandbox) -> WorkRetryClass {
    if crate::retry_rules::sandbox_interactive(
        matches!(sandbox.status, SandboxStatus::Provisioning),
        matches!(sandbox.status, SandboxStatus::Reviving),
    ) {
        WorkRetryClass::Interactive
    } else {
        WorkRetryClass::Maintenance
    }
}

pub use crate::operation_rules::replaced_runtime;

/// A prior long due time identifies an already published probe without a field
/// that would make retained work unreadable to an older image.
// formal: core — Parse both legacy RFC3339 clocks, then compare the proved probe interval | operation_rules::published_probe
pub fn has_probe_delay(updated_at: &str, ready_at: &str) -> bool {
    let Some((updated, ready)) =
        seconds_from_rfc3339(updated_at).zip(seconds_from_rfc3339(ready_at))
    else {
        return false;
    };
    crate::operation_rules::published_probe(updated, ready, WORK_RETRY_PROBE_INTERVAL.as_secs())
}

pub struct RetryTelemetry {
    worker: &'static str,
    step: &'static str,
    object_id: String,
    attempts: u32,
    failure: WorkRetryFailure,
    parked: bool,
    ready_at: String,
}

impl RetryTelemetry {
    // formal: blocked — Legacy Agent work/status projection, timestamp formatting and saturated attempt count | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn agent(
        agent: &Agent,
        failure: WorkRetryFailure,
        decision: WorkRetryDecision,
        ready_at: SystemTime,
    ) -> Self {
        Self {
            worker: "agent",
            step: agent.status.as_str(),
            object_id: agent.id.to_string(),
            attempts: agent.work.attempts.saturating_add(1),
            failure,
            parked: decision.parked,
            ready_at: rfc3339_at(ready_at),
        }
    }

    // formal: blocked — Legacy Sandbox work/status projection, timestamp formatting and saturated attempt count | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn sandbox(
        sandbox: &Sandbox,
        failure: WorkRetryFailure,
        decision: WorkRetryDecision,
        ready_at: SystemTime,
    ) -> Self {
        Self {
            worker: "sandbox",
            step: sandbox.status.as_str(),
            object_id: sandbox.id.to_string(),
            attempts: sandbox.work.attempts.saturating_add(1),
            failure,
            parked: decision.parked,
            ready_at: rfc3339_at(ready_at),
        }
    }

    /// Call only after the fenced write is known to have committed.
    // formal: blocked — Metrics and tracing effects conditional on exact parked retry decision | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn published(self) {
        metrics::counter!("cma_work_retries_total", "worker" => self.worker,
            "step" => self.step, "failure_class" => self.failure.label(),
            "parked" => if self.parked { "true" } else { "false" })
        .increment(1);
        if self.parked {
            // Claims update updated_at, so do not pretend this is an exact
            // entry/exit count. Durable occupancy is sampled separately.
            metrics::counter!("cma_work_parked_retries_total", "worker" => self.worker,
                "step" => self.step, "failure_class" => self.failure.label())
            .increment(1);
            tracing::warn!(target: "cma::sandbox::work_retry", worker = self.worker, object_id = %self.object_id, step = self.step,
                failure_class = self.failure.label(), attempts = self.attempts,
                next_probe_at = %self.ready_at, "Work retry budget exhausted; pending work parked");
        }
    }
}
