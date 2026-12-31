//! The custody and the replay of the stored Agent lifecycle operations.
use layer2_core::StoreError;
use mongodb::{bson::Document, error::Error};

pub mod claims;
pub mod rules;
pub mod winner;
pub mod writes;

/// The fields of one stored operation that its custody and its replay read.
#[derive(Clone, Copy, Debug)]
pub struct OperationFields<'a> {
    pub id: &'a str,
    pub schema_version: i64,
    pub shard_id: Option<u16>,
    pub status: &'a str,
    pub claim: Option<&'a Document>,
    pub lease_token: Option<&'a str>,
    pub events: &'a [writes::LifecycleEvent],
    /// The digest of the request, unless the operation was stored without one.
    pub saved_digest: Option<&'a str>,
}

/// Borrow the fields of a stored operation. The application owns its record.
pub type ReadFields<R> = for<'a> fn(&'a R) -> OperationFields<'a>;

/// Why an operation was not read or written.
#[derive(Debug, thiserror::Error)]
pub enum OperationError {
    #[error(transparent)]
    Refused(#[from] StoreError),
    #[error(transparent)]
    Driver(#[from] Error),
}
