//! The application's guarded transactions, as the writers use them.
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use mongodb::{error::Error, ClientSession};

#[doc(hidden)]
pub mod rules;

/// Every call ends its server session when it is cancelled while a command is sent.
pub trait WriterTransactions {
    fn begin(session: &mut ClientSession) -> BoxFuture<'_, Result<(), Error>>;
    /// Commit with the bounded retries of the application. `Unknown` may have been committed.
    fn commit(session: &mut ClientSession) -> BoxFuture<'_, CommitResolution<Error>>;
    fn abort(session: &mut ClientSession) -> BoxFuture<'_, ()>;
}
