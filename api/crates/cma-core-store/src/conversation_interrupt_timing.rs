//! One content-free record after a slow, failed or cancelled interrupt bind.
use cma_kit_mongo::transactions::driver_code;
use layer2_core::sandbox::agent_io::{CommandClaim, InterruptBindReject, INTERRUPT_TIMING_TARGET};
use layer2_core::sandbox::store::SandboxStoreError;
use std::time::Duration;
use tokio::time::Instant;

pub mod rules;
mod write_admission;

pub use rules::Stage;
use rules::{record, retry_attempt, write_conflict, Record};
pub use write_admission::classify_write_admission;

// Keep ordinary output writes free of clock reads and timer storage.
pub struct Timing<'a>(Option<Box<Report<'a>>>);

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
    // formal: blocked — tokio::time::Instant initializes the optional timed claim only when one exists. | conversation_interrupt_timing::an_unfinished_interrupt_reports_its_outcome_and_stage_times
    pub fn new(claim: Option<&'a CommandClaim>) -> Self {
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

    // formal: core — Advance the active timer and count a checked retry transition. | conversation_interrupt_timing::rules::retry_attempt
    pub fn enter(&mut self, next: Stage) {
        if let Some(report) = self.0.as_mut() {
            report.advance();
            if retry_attempt(report.stage, next) {
                report.attempts += 1;
            }
            report.stage = next;
        }
    }

    // formal: core — Count only the MongoDB write-conflict code when a timer is active. | conversation_interrupt_timing::rules::write_conflict
    pub fn driver_error(&mut self, error: &mongodb::error::Error) {
        if let Some(report) = self.0.as_mut() {
            report.write_conflicts += usize::from(write_conflict(driver_code(error)));
        }
    }

    // formal: blocked — layer2_core::sandbox::store::SandboxStoreError supplies the completion category for telemetry. | conversation_interrupt_timing::an_unfinished_interrupt_reports_its_outcome_and_stage_times
    pub fn finish<T>(&mut self, result: &Result<T, SandboxStoreError>) {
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
    // formal: blocked — tokio::time::Instant computes time elapsed in the current stage. | conversation_interrupt_timing::an_unfinished_interrupt_reports_its_outcome_and_stage_times
    fn advance(&mut self) {
        let now = Instant::now();
        self.elapsed[self.stage as usize] += now - self.since;
        self.since = now;
    }
}

impl Drop for Report<'_> {
    // formal: core — Emit only the selected outcome with the original timing fields. | conversation_interrupt_timing::rules::record
    fn drop(&mut self) {
        self.advance();
        let total = self.since - self.started;
        let policy = record(self.outcome == "committed", total.as_millis());
        if policy == Record::Skip {
            return;
        }
        let micros = |stage: Stage| self.elapsed[stage as usize].as_micros() as u64;
        let rejection =
            InterruptBindReject::first(self.command).filter(|_| policy == Record::Uncommitted);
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
