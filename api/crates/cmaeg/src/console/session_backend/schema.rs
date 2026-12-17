//! Compatibility exports for the storage-owned Console session schema.
use super::StoreError;
pub(super) use crate::records::schema_console::QUOTA;
pub use crate::records::schema_console::{indexes, migrate, role, validator, verify, COLLECTION};
use mongodb::Database;

/// Check optional runtime privileges only when shared Console mode is enabled.
/// The gateway's existing verifier remains responsible for unrelated grants.
pub async fn verify_grants(db: &Database) -> Result<(), StoreError> {
    let authority = crate::serve_storage::mongo_authority().map_err(|_| StoreError::Invalid)?;
    crate::records::schema_console::verify_grants_with_authority(db, authority).await
}
