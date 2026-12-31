//! The custody and the replay of the stored Agent lifecycle operations.
use layer2_core::StoreError;
use mongodb::{bson::Document, error::Error};
use serde::de::DeserializeOwned;

pub mod claims;
pub mod rules;
pub mod winner;
pub mod writes;

/// The fields of one stored operation that its custody and its replay read.
pub trait LifecycleOperation: DeserializeOwned + Send + Sync + Unpin {
    fn id(&self) -> &str;
    fn schema_version(&self) -> i64;
    fn shard_id(&self) -> Option<u16>;
    fn status(&self) -> &str;
    fn claim(&self) -> Option<&Document>;
    fn lease_token(&self) -> Option<&str>;
    fn events(&self) -> &[writes::LifecycleEvent];
    /// The digest of the request, unless the operation was stored without one.
    fn saved_digest(&self) -> Option<&str>;
    /// Compute the digest of the stored request.
    fn request_digest(&self) -> Result<String, StoreError>;
}

/// Why an operation was not read or written.
#[derive(Debug, thiserror::Error)]
pub enum OperationError {
    #[error(transparent)]
    Refused(#[from] StoreError),
    #[error(transparent)]
    Driver(#[from] Error),
}
