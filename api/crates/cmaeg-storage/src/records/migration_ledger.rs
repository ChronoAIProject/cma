//! Shared migration ledger identity and collection-scoped grants.
use mongodb::bson::Document;

pub const LEDGER: &str = "eg_migration_ledger";

pub fn migration_role(role: Document, database: &str) -> Document {
    cma_service_migrations::migration_role(role, database, LEDGER)
}
