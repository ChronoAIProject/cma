use crate::failure::{Result, RuntimeError};
use crate::mutation_journal::{self as v1, Record};
use crate::mutation_ledger::Ledger;
use cma_runtime::mutation_receipt::{publish_commit, recovery_error, TicketAction};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(test)]
#[path = "ticket_tests.rs"]
mod tests;

pub(crate) struct Ticket {
    backend: Backend,
    terminal: Option<Arc<AtomicBool>>,
}

/// Local proof that this exact recovery ticket acknowledged a terminal commit.
/// Error retryability alone says nothing about the durability of its outcome.
pub(crate) struct TerminalCommit(Arc<AtomicBool>);

impl TerminalCommit {
    // formal: core — Observe only this ticket by acquire load and preserve the exact unacknowledged or retryable error. | mutation_receipt::recovery_error
    pub(crate) fn absorb<T>(self, result: Result<T>) -> Result<()> {
        match result {
            Ok(_) => Ok(()),
            Err(error)
                if recovery_error(error.retryable, None) == TicketAction::Observe
                    && recovery_error(error.retryable, Some(self.0.load(Ordering::Acquire)))
                        == TicketAction::Absorb =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}
enum Backend {
    Legacy(v1::Ticket),
    Indexed(Arc<Ledger>, Record),
}
impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mutation ticket")
    }
}
impl Ticket {
    pub(super) fn legacy(ticket: v1::Ticket) -> Self {
        Self {
            backend: Backend::Legacy(ticket),
            terminal: None,
        }
    }
    pub(super) fn indexed(ledger: Arc<Ledger>, record: Record) -> Self {
        Self {
            backend: Backend::Indexed(ledger, record),
            terminal: None,
        }
    }
    pub(crate) fn track_terminal(mut self) -> (Self, TerminalCommit) {
        let terminal = Arc::new(AtomicBool::new(false));
        self.terminal = Some(Arc::clone(&terminal));
        (self, TerminalCommit(terminal))
    }
    pub(crate) async fn complete<T: Serialize + Sync>(self, receipt: &T) -> Result<()> {
        let result = match self.backend {
            Backend::Legacy(ticket) => ticket.complete(receipt),
            Backend::Indexed(ledger, record) => ledger.finish(record.completed(receipt)?).await,
        };
        confirm(self.terminal, result)
    }
    pub(crate) async fn fail(self, error: &RuntimeError) -> Result<()> {
        let result = match self.backend {
            Backend::Legacy(ticket) => ticket.fail(error),
            Backend::Indexed(ledger, record) => ledger.finish(record.failed(error, false)?).await,
        };
        confirm(self.terminal, result)
    }
}

// formal: core — Publish success to the bound atomic flag by release store and return the original result. | mutation_receipt::publish_commit
fn confirm<T>(terminal: Option<Arc<AtomicBool>>, result: Result<T>) -> Result<T> {
    if let Some(flag) = publish_commit(terminal, result.is_ok()) {
        flag.store(true, Ordering::Release);
    }
    result
}
