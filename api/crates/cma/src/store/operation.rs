//! Startup schema and compatibility entry points for the operation ledger.
use cma_core_store::{operation_claims::expiry_index, CoreStore};
use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError};
use mongodb::{bson::Document, Collection, Database};

pub(super) use cma_core_store::operation_claims::{completion_update, OPERATIONS};

use super::schema;

#[derive(Clone)]
pub struct MongoOperationStore(CoreStore);

impl MongoOperationStore {
    #[cfg(test)]
    pub(crate) async fn open_for_test(
        client: &mongodb::Client,
        database: &str,
    ) -> Result<Self, StoreError> {
        Self::open(client, database).await
    }

    #[cfg(test)]
    pub(super) async fn open(client: &mongodb::Client, database: &str) -> Result<Self, StoreError> {
        let database = client.database(database);
        Self::prepare_schema(&database).await?;
        Ok(Self::handles(&database))
    }

    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[OPERATIONS]).await?;
        let operations: Collection<Document> =
            super::durability::majority_collection(database, OPERATIONS);
        schema::startup_indexes(&operations, [expiry_index()])
            .await
            .map_err(|error| StoreError::Unavailable(format!("operation outcome index: {error}")))
    }

    pub(super) fn handles(database: &Database) -> Self {
        Self(CoreStore::new(database.clone()))
    }
}

#[async_trait::async_trait]
impl OperationStore for MongoOperationStore {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        self.0.reserve(claim).await
    }

    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        self.0.reserve_detailed(claim).await
    }

    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        self.0.complete(claim, outcome).await
    }

    fn supports_folded_command_claim(&self) -> bool {
        self.0.supports_folded_command_claim()
    }
}

#[cfg(test)]
#[path = "operation_tests.rs"]
mod tests;
