//! Debug records for transaction and Manager member commands.
//! A driver session can be reused. Join command intervals in order within
//! each replica and session hash, ending at its next terminal command.
use cma_kit_mongo::transactions::driver_code;
use mongodb::{
    bson::{Bson, Document},
    error::Error,
};
use tokio::time::Instant;

use super::terminal_rules::{command_outcome, CommandOutcome};

/// Permits and commands take their numbers from one counter.
pub use cma_operation_runner::agent_ownership::member_timing::{
    enabled, hash, micros, next_id, TARGET,
};

// formal: no decision — Hash the driver's binary session ID and omit any other shape.
fn session_hash(session: &Document) -> Option<String> {
    match session.get("id")? {
        Bson::Binary(id) => Some(hash(&id.bytes)),
        _ => None,
    }
}

pub struct CommandTiming {
    pub id: u64,
    pub session: Option<String>,
    pub permit_id: Option<u64>,
    operation: &'static str,
    started: Instant,
    finished: bool,
}

impl CommandTiming {
    // formal: no decision — Start one record with the admitted permit of the same session.
    pub fn start(operation: &'static str, session: Option<&Document>) -> Option<Self> {
        enabled().then(|| Self {
            id: next_id(),
            operation,
            session: session.and_then(session_hash),
            permit_id: session.and_then(super::guarded::admitted_permit_id),
            started: Instant::now(),
            finished: false,
        })
    }

    // formal: no decision — Replace the diagnostic permit number.
    pub fn set_permit(&mut self, permit_id: Option<u64>) {
        self.permit_id = permit_id;
    }

    // formal: no decision — Record the elapsed deadline.
    pub fn deadline(&mut self) {
        self.finished = true;
        self.emit("deadline", None, None, None);
    }

    // formal: core — Classify the driver result by its error and code, then record it. | driver boundary | MongoDB supplies the error and its code. | transaction_terminal::terminal_rules::command_outcome
    pub fn finish<T>(&mut self, result: &mongodb::error::Result<T>, matched: Option<u64>) {
        self.finished = true;
        let error = result.as_ref().err();
        let code = error.and_then(driver_code);
        let outcome = match command_outcome(error.is_some(), code) {
            CommandOutcome::Succeeded => "ok",
            CommandOutcome::WriteConflict => "write_conflict",
            CommandOutcome::DriverError => "driver_error",
        };
        self.emit(outcome, code, matched, error);
    }

    // formal: no decision — Write the collected fields to the debug target.
    fn emit(
        &self,
        outcome: &'static str,
        code: Option<i32>,
        matched: Option<u64>,
        error: Option<&Error>,
    ) {
        tracing::debug!(target: TARGET, parent: None,
            operation = self.operation,
            command_id = self.id,
            session_sha256 = self.session.as_deref(),
            permit_id = self.permit_id,
            elapsed_us = micros(self.started.elapsed()),
            outcome,
            driver_code = code,
            matched,
            transient_transaction = error.map(|error| error.contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR)),
            unknown_commit = error.map(|error| error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)),
            "Manager MongoDB operation finished"
        );
    }
}

impl Drop for CommandTiming {
    // formal: no decision — Record a command dropped before its result as cancelled.
    fn drop(&mut self) {
        if !self.finished {
            self.emit("cancelled", None, None, None);
        }
    }
}
