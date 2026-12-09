//! Preserve gateway authority arguments at the storage boundary.
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use cma_service_migrations::mongodb_authority::SharedSchemaPolicy;
use mongodb::Database;

pub use cmaeg_storage::records::schema_console::{
    bounded, indexes, migrate, role, validator, verify, StoreError, COLLECTION, QUOTA,
    SERVER_TIMEOUT, TIMEOUT,
};

pub async fn verify_grants_with_authority(
    db: &Database,
    authority: MongoAuthorityMode,
) -> Result<(), StoreError> {
    let policy = match authority {
        MongoAuthorityMode::Isolated => SharedSchemaPolicy::Isolated,
        MongoAuthorityMode::SharedSchema => SharedSchemaPolicy::SharedSchema,
    };
    cmaeg_storage::records::schema_console::verify_grants_with_authority(db, policy).await
}
