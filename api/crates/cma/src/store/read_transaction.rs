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

/// Start a session and `reader`'s snapshot transaction on it. `None`: a
/// transient failure ended this attempt; take another within the budget.
pub(super) async fn open(
    client: &mongodb::Client,
    reader: &'static str,
) -> Result<Option<ClientSession>, Error> {
    let mut session = client.start_session().await?;
    Ok(match start(&mut session, reader).await? {
        ReadStart::Started => Some(session),
        ReadStart::Retry => None,
    })
}

/// Start `reader`'s snapshot transaction on `session`.
pub(super) async fn start(
    session: &mut ClientSession,
    reader: &'static str,
) -> Result<ReadStart, Error> {
    let Err(failure) = start_transaction_with_phase(session, WorkFenceAbort::BestEffort).await
    else {
        return Ok(ReadStart::Started);
    };
    tracing::warn!(
        parent: None,
        reader,
        phase = failure.phase,
        driver_code = driver_code(&failure.error),
        transient = is_transient(&failure.error),
        "authorization read transaction did not start"
    );
    after_failed_start(failure.error)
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
