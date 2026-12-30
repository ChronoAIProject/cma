//! One content-free record after a slow, failed or cancelled interrupt bind.
use super::SandboxStoreError;
use layer2_core::sandbox::agent_io::{CommandClaim, InterruptBindReject, INTERRUPT_TIMING_TARGET};
use std::time::Duration;
use tokio::time::Instant;

const SLOW: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
pub(super) enum Stage {
    FleetLog,
    AgentWrites,
    PlatformGuard,
    Adoption,
    Backoff,
    MemberAdmission,
    Transaction,
    Reconciliation,
}

// Keep ordinary output writes free of clock reads and timer storage.
pub(super) struct Timing<'a>(Option<Box<Report<'a>>>);

struct Report<'a> {
    command: &'a str,
    started: Instant,
    since: Instant,
    stage: Stage,
    elapsed: [Duration; 8],
    attempts: usize,
    write_conflicts: usize,
    outcome: &'static str,
}

impl<'a> Timing<'a> {
    pub(super) fn new(claim: Option<&'a CommandClaim>) -> Self {
        let Some(claim) = claim else {
            return Self(None);
        };
        let now = Instant::now();
        Self(Some(Box::new(Report {
            command: claim.command_id.as_str(),
            started: now,
            since: now,
            stage: Stage::FleetLog,
            elapsed: [Duration::ZERO; 8],
            attempts: 0,
            write_conflicts: 0,
            outcome: "cancelled",
        })))
    }

    pub(super) fn enter(&mut self, next: Stage) {
        if let Some(report) = self.0.as_mut() {
            report.advance();
            if matches!(
                (report.stage, next),
                (Stage::Backoff, Stage::MemberAdmission)
            ) {
                report.attempts += 1;
            }
            report.stage = next;
        }
    }

    pub(super) fn driver_error(&mut self, error: &mongodb::error::Error) {
        if let Some(report) = self.0.as_mut() {
            report.write_conflicts += usize::from(crate::store::driver_code(error) == Some(112));
        }
    }

    pub(super) fn finish<T>(&mut self, result: &Result<T, SandboxStoreError>) {
        if let Some(report) = self.0.as_mut() {
            report.outcome = match result {
                Ok(_) => "committed",
                Err(SandboxStoreError::Conflict) => "conflict",
                Err(SandboxStoreError::SequenceConflict) => "sequence_conflict",
                Err(SandboxStoreError::Unavailable(_)) => "unavailable",
                Err(_) => "failed",
            };
        }
    }
}

impl Report<'_> {
    fn advance(&mut self) {
        let now = Instant::now();
        self.elapsed[self.stage as usize] += now - self.since;
        self.since = now;
    }
}

impl Drop for Report<'_> {
    fn drop(&mut self) {
        self.advance();
        let total = self.since - self.started;
        if self.outcome == "committed" && total < SLOW {
            return;
        }
        let micros = |stage: Stage| self.elapsed[stage as usize].as_micros() as u64;
        let rejection =
            InterruptBindReject::first(self.command).filter(|_| self.outcome != "committed");
        tracing::warn!(target: INTERRUPT_TIMING_TARGET, parent: None,
            event = "interrupt_store_timing",
            command_id = %format_args!("{:.128}", self.command),
            outcome = self.outcome, last_stage = ?self.stage, total_us = total.as_micros() as u64,
            prepare_fleet_log_us = micros(Stage::FleetLog),
            agent_writes_us = micros(Stage::AgentWrites),
            platform_guard_us = micros(Stage::PlatformGuard),
            adoption_us = micros(Stage::Adoption),
            backoff_us = micros(Stage::Backoff),
            member_admission_us = micros(Stage::MemberAdmission),
            transaction_us = micros(Stage::Transaction),
            reconciliation_us = micros(Stage::Reconciliation),
            attempts = self.attempts, write_conflicts = self.write_conflicts,
            bind_reject_at = rejection.map(|(stage, _)| tracing::field::debug(stage)),
            queue_remaining_ms = rejection.map(|(_, remaining)| remaining),
            "Measured interrupt store bind");
    }
}

#[cfg(test)]
#[path = "../../cma/src/store/agent_conversation_store/interrupt_timing/tests.rs"]
mod tests;
