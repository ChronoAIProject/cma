//! Custody for the outer Agent Create operation.
use super::*;
use crate::agent_lifecycle::payload_digest;
use crate::store::{
    agent_ownership::{terminated_incarnation_filter, MEMBERS},
    creation_outcomes::publication::{claim_identity, live_claim},
};
pub(crate) use cma_core_store::agent_lifecycle_operations::claims::LifecycleTakeover;
use cma_core_store::agent_lifecycle_operations::{
    claims::{claim_snapshot, holds_claim, seal_claim, LostClaims, OperationClaims},
    LifecycleOperation,
};
use mongodb::bson::Document;

impl LifecycleOperation for LifecycleRecord {
    fn id(&self) -> &str {
        &self.id
    }

    fn schema_version(&self) -> i64 {
        self.document_schema_version
    }

    fn shard_id(&self) -> Option<u16> {
        self.shard_id
    }

    fn status(&self) -> &str {
        &self.status
    }

    fn claim(&self) -> Option<&Document> {
        self.op_lease.as_ref()
    }

    fn lease_token(&self) -> Option<&str> {
        self.lease_token.as_deref()
    }

    fn events(&self) -> &[LifecycleEvent] {
        &self.events
    }

    fn saved_digest(&self) -> Option<&str> {
        self.payload_sha256.as_deref()
    }

    fn request_digest(&self) -> Result<String, StoreError> {
        payload_digest(&self.input.request)
    }
}

impl MongoAgentLifecycleStore {
    #[cfg(test)]
    pub(crate) async fn claim(&self, id: &str) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claim_for_member(id, "lifecycle-fixture-member", false)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn claim_connection_wait(
        &self,
        id: &str,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claim_for_member(id, "lifecycle-fixture-member", true)
            .await
    }

    pub(crate) async fn claim_for_member(
        &self,
        id: &str,
        member: &str,
        connection_wait: bool,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claims()
            .claim_for_member(id, member, connection_wait)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn discover_lost_claims(
        &self,
        live_members: Vec<String>,
        buckets: &[u16],
        include_unsharded: bool,
    ) -> Result<Vec<LifecycleTakeover>, StoreError> {
        let asked = LostClaims {
            live_members: &live_members,
            buckets,
            include_unsharded,
        };
        self.claims()
            .discover_lost_claims(asked)
            .await
            .map_err(store_error)
    }

    /// Compare all of the terminated incarnation's custody even if its
    /// fallback lease is still live.
    pub(crate) async fn take_over_verified_lifecycle(
        &self,
        previous: &LifecycleTakeover,
        successor: &str,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claims()
            .take_over(previous, successor)
            .await
            .map_err(store_error)
    }

    fn claims(&self) -> OperationClaims<'_, LifecycleRecord> {
        OperationClaims {
            operations: &self.operations,
            members: self.database().collection(MEMBERS),
            ended: terminated_incarnation_filter(),
        }
    }
}

/// Seal the outer claim in the transaction which admits fresh child work. The
/// operation may change hands while the new child is being planned.
pub(in crate::store) async fn seal_child_admission(
    database: &Database,
    owner: &str,
    operation_id: &str,
    token: &str,
    session: &mut mongodb::ClientSession,
) -> mongodb::error::Result<bool> {
    let claim = live_claim(operation_id, token);
    seal_claim(&database.collection(COLLECTION), claim, owner, session).await
}

impl LifecycleRecord {
    pub(in crate::store) fn claim_snapshot_filter(&self) -> Document {
        claim_snapshot(self)
    }

    pub(in crate::store) fn matches_token(&self, token: &str) -> bool {
        holds_claim(self, token, claim_identity(token))
    }
}
