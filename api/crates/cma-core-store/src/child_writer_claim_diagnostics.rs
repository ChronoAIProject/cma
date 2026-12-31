//! Attribute contention without retaining documents, identifiers or driver text.
use std::time::Instant;

use mongodb::error::{Error, ErrorKind, WriteFailure};

pub mod rules;

pub struct ClaimDiagnostics {
    pub phase: &'static str,
    attempt: usize,
    started: Instant,
    only_parent_write_conflicts: bool,
}

impl ClaimDiagnostics {
    // formal: no decision — Initialize the attempt, clock and empty contention history.
    pub fn start() -> Self {
        Self {
            phase: "start",
            attempt: 0,
            started: Instant::now(),
            only_parent_write_conflicts: true,
        }
    }

    // formal: no decision — Store the supplied attempt and the fixed initial phase.
    pub fn attempt(&mut self, attempt: usize) {
        self.attempt = attempt;
        self.phase = "start";
    }

    // formal: no decision — Return the accumulated contention flag.
    pub fn exhausted_on_parent_write_conflicts(&self) -> bool {
        self.only_parent_write_conflicts
    }

    // formal: core — Apply the checked history rule to the outer driver code and current phase and render the fixed bounded diagnostic. | child_writer_claim_diagnostics::rules::remains_parent_write_conflict
    pub fn transient(&mut self, error: &Error) -> String {
        let code = match error.kind.as_ref() {
            ErrorKind::Command(error) => Some(error.code),
            ErrorKind::Write(WriteFailure::WriteError(error)) => Some(error.code),
            _ => None,
        };
        self.only_parent_write_conflicts = rules::remains_parent_write_conflict(
            self.only_parent_write_conflicts,
            self.phase,
            code,
        );
        tracing::info!(
            child_kind = "agent",
            phase = self.phase,
            attempt = self.attempt,
            driver_code = code,
            elapsed_ms = rules::claim_elapsed_millis(self.started.elapsed().as_millis()),
            "Writer claim transaction definitively aborted"
        );
        // The scheduler logs exhaustion. Give it bounded diagnostic values,
        // never the driver's message, which may contain document content.
        format!(
            "kind=agent phase={} attempt={} driver_code={code:?}",
            self.phase, self.attempt
        )
    }
}
