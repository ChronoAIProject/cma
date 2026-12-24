//! Open the snapshot transaction of an authorization read within the read's
//! own retry budget.
//!
//! Starting runs the transaction's first server command, the collectionless
//! snapshot barrier (`transaction_barrier.rs`), and ends the transaction when
//! that fails. A failure the driver labels transient is retried on a fresh
//! session exactly like a transient failure of the read that follows; any
//! other failure is final for the caller to map.
use mongodb::{error::Error, ClientSession};

use super::member_write_diagnostics::driver_code;
use super::sandbox_mongo::{is_transient, start_transaction_with_phase, WorkFenceAbort};

mod to_cma_core_store;
pub(super) use to_cma_core_store::open;
pub(super) use to_cma_core_store::start;

/// How an authorization read's transaction opened.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReadStart {
    /// The snapshot is open; read in it.
    Started,
    /// A transient failure ended this attempt; take a fresh session within the
    /// caller's attempt budget.
    Retry,
}

/// Only a failure the driver labels transient, and not an uncertain earlier
/// commit, gets another attempt.
fn after_failed_start(error: Error) -> Result<ReadStart, Error> {
    if is_transient(&error) {
        Ok(ReadStart::Retry)
    } else {
        Err(error)
    }
}

#[cfg(test)]
#[path = "read_transaction_tests.rs"]
mod tests;
