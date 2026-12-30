//! Diagnostics for aged or repeatedly claimed lifecycle operations.

mod rules;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use layer1_public::rest::AgentLifecycleFailure;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::Workspace;
use layer2_core::SandboxId;
use mongodb::bson::DateTime;
use sha2::{Digest, Sha256};

use super::worker::fenced_timeout::{ExecError, Outcome};
use crate::store::LifecycleRecord;

static CLAIMS: LazyLock<Mutex<ClaimLog>> = LazyLock::new(|| Mutex::new(ClaimLog::default()));

#[derive(Default)]
struct ClaimLog {
    last_prune: Option<Instant>,
    claimed: HashMap<String, Instant>,
}

impl ClaimLog {
    // formal: core — Use one process-local timestamp per operation and prune only expired entries. | rules::claim_due
    fn take(&mut self, id: &str, now: Instant) -> bool {
        let due = |then| rules::claim_due(now.saturating_duration_since(then).as_millis());
        if self.last_prune.is_none_or(due) {
            self.claimed.retain(|_, at| !due(*at));
            self.last_prune = Some(now);
        }
        if self.claimed.get(id).is_some_and(|at| !due(*at)) {
            return false;
        }
        self.claimed.insert(id.to_owned(), now);
        true
    }
}

pub(crate) struct Operation {
    id: String,
    sandbox_id: Option<String>,
    kind: String,
    status: &'static str,
    phase: &'static str,
    step: &'static str,
    attempts: u32,
    fence: Option<u64>,
    accepted_ms: i64,
    last_error_kind: &'static str,
}

impl Operation {
    // formal: core — Copy only the approved claim fields from the durable Agent creation. | rules::is_agent_id, rules::is_sandbox_id, rules::agent_phase, rules::agent_step, rules::previous_agent_error
    pub(crate) fn agent(record: &LifecycleRecord, fence: Option<u64>) -> Self {
        let id = if rules::is_agent_id(record.id.as_bytes()) {
            record.id.clone()
        } else {
            numbered_id(&record.id)
        };
        Self {
            id,
            sandbox_id: recorded_sandbox_id(record.sandbox_id.as_deref()),
            kind: "create_agent".into(),
            status: "running",
            phase: rules::agent_phase(&record.phase),
            step: rules::agent_step(
                record
                    .events
                    .last()
                    .map_or("", |event| event.status.as_str()),
            ),
            attempts: record.attempts,
            fence,
            accepted_ms: record.created_at.timestamp_millis(),
            last_error_kind: rules::previous_agent_error(
                matches!(
                    record.failure.as_ref(),
                    Some(AgentLifecycleFailure::SandboxLimitReached { .. })
                ),
                record.error.is_some(),
            ),
        }
    }

    // formal: core — Copy the claimed Workspace's numbered lease when one exists. | rules::lease_admission_ms
    pub(crate) fn workspace(workspace: &Workspace) -> Option<Self> {
        let lease = workspace.operation_lease()?;
        Some(Self::numbered(
            &workspace.sandbox_id,
            lease,
            workspace.status.name(),
            workspace.work.attempts,
        ))
    }

    // formal: core — Report an existing numbered Workspace operation after its terminal write. | Self::finished
    pub(crate) fn workspace_finished(workspace: &Workspace, outcome: End) {
        if let Some(operation) = Self::workspace(workspace) {
            operation.finished(outcome);
        }
    }

    // formal: core — Project the numbered operation without copying its arbitrary request ID or custody holder. | rules::is_sandbox_id, rules::lease_admission_ms, rules::attempt_number
    pub(crate) fn numbered(
        sandbox_id: &SandboxId,
        lease: &ActiveOpLease,
        status: &'static str,
        retries: u32,
    ) -> Self {
        Self {
            id: numbered_id(&lease.op_id),
            sandbox_id: recorded_sandbox_id(Some(sandbox_id.as_str())),
            kind: format!("{:?}", lease.op_kind),
            status,
            phase: match lease.phase {
                OpExecPhase::Executing => "executing",
                OpExecPhase::FencingRollback => "fencing_rollback",
            },
            step: "unrecorded",
            attempts: rules::attempt_number(retries),
            fence: Some(lease.op_fence),
            // The ordinary numbered lease keeps its admission deadline across takeovers.
            // A qualification-only extension can understate the age.
            accepted_ms: rules::lease_admission_ms(
                lease.deadline_at_ms,
                lease.op_kind.hard_deadline().as_millis() as i64,
            ),
            // The numbered lease snapshot has no typed previous error.
            last_error_kind: "unrecorded",
        }
    }

    // formal: core — Emit qualifying claims once per local rolling interval. | rules::qualifies, rules::claim_due
    pub(crate) fn claimed(&self) {
        self.claimed_at(&CLAIMS, Instant::now, DateTime::now().timestamp_millis());
    }

    // formal: core — Obtain a local log slot for a qualifying operation and emit only its approved fields. | rules::age_ms, rules::qualifies, rules::claim_due
    fn claimed_at(
        &self,
        claims: &Mutex<ClaimLog>,
        local_now: impl FnOnce() -> Instant,
        now_ms: i64,
    ) {
        let age = rules::age_ms(now_ms, self.accepted_ms);
        if !tracing::enabled!(tracing::Level::INFO) || !rules::qualifies(self.attempts, age) {
            return;
        }
        let emit = claims
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(&self.id, local_now());
        if emit {
            tracing::info!(parent: None, operation_id = %self.id,
                sandbox_id = self.sandbox_id.as_deref(), kind = %self.kind, status = self.status,
                phase = self.phase, step = self.step, attempts = self.attempts,
                fence = self.fence, age_seconds = age / 1_000,
                last_error_kind = self.last_error_kind, "Lifecycle operation claimed");
        }
    }

    // formal: core — Convert a terminal numbered dispatch result to its diagnostic outcome. | rules::dispatch_end
    pub(crate) fn dispatch_finished(&self, result: &Result<Outcome, ExecError>) {
        let dispatch = match result {
            Ok(Outcome::Published) => rules::Dispatch::Published,
            Ok(Outcome::RolledBack) => rules::Dispatch::RolledBack,
            Ok(
                Outcome::RetryScheduled
                | Outcome::AwaitingQuiescence
                | Outcome::StaleFence
                | Outcome::Superseded,
            )
            | Err(_) => rules::Dispatch::Pending,
        };
        if let Some(outcome) = rules::dispatch_end(dispatch) {
            self.finished(outcome);
        }
    }

    // formal: core — Emit qualifying terminal outcomes independently of the local claim limiter. | rules::age_ms, rules::qualifies
    pub(crate) fn finished(&self, outcome: End) {
        self.finished_at(outcome, DateTime::now().timestamp_millis());
    }

    // formal: core — Evaluate the terminal age and emit only the assigned outcome and approved identity fields. | rules::age_ms, rules::qualifies
    fn finished_at(&self, outcome: End, now_ms: i64) {
        let age = rules::age_ms(now_ms, self.accepted_ms);
        if rules::qualifies(self.attempts, age) {
            tracing::info!(parent: None, operation_id = %self.id,
                sandbox_id = self.sandbox_id.as_deref(), kind = %self.kind, outcome = ?outcome,
                attempts = self.attempts, age_seconds = age / 1_000,
                "Lifecycle operation ended");
        }
    }
}

pub(crate) use rules::End;

// formal: core — Retain the exact persisted Sandbox ID when it has the generated format. | rules::is_sandbox_id
fn recorded_sandbox_id(id: Option<&str>) -> Option<String> {
    id.filter(|value| rules::is_sandbox_id(value.as_bytes()))
        .map(str::to_owned)
}

// formal: no decision — Format the supplied operation ID's digest for stable correlation without emitting the raw key.
fn numbered_id(id: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(id.as_bytes()))
}

#[cfg(test)]
mod tests;
