//! A request that loses the insert for its scope answers with the operation
//! that won it, never with a second operation.

use super::*;
use crate::agent_lifecycle::payload_digest;
use cma_core_store::agent_lifecycle_operations::winner::{self, IngressRequest, StoredOperations};
use mongodb::bson::Timestamp;

impl MongoAgentLifecycleStore {
    fn stored(&self) -> StoredOperations<'_, LifecycleRecord> {
        StoredOperations {
            operations: &self.operations,
            fields: LifecycleRecord::fields,
            request_digest: |record| payload_digest(&record.input.request),
        }
    }

    pub(super) async fn lookup_ingress(
        &self,
        owner: &SubjectId,
        key: &str,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        let request = IngressRequest {
            owner: owner.as_str(),
            key,
            digest: || payload_digest(request),
        };
        winner::lookup_ingress(&self.stored(), request, None)
            .await
            .map_err(store_error)
    }

    /// Reads the operation that won this scope, no earlier than at `met_at`.
    pub(super) async fn read_winner(
        &self,
        record: &LifecycleRecord,
        met_at: Option<Timestamp>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        let request = IngressRequest {
            owner: &record.owner,
            key: &record.key,
            digest: || payload_digest(&record.input.request),
        };
        let winner = winner::read_winner(&self.stored(), request, met_at)
            .await
            .map_err(store_error)?;
        Ok(CreateResult::Existing(Box::new(winner)))
    }
}

#[cfg(test)]
#[path = "winner_tests.rs"]
mod tests;
