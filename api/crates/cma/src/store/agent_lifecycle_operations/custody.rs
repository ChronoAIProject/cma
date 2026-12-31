//! Custody for the outer Agent Create operation.
use super::*;
use crate::store::{
    agent_ownership::{terminated_incarnation_filter, MEMBERS},
    creation_outcomes::publication::{claim_identity, live_claim},
};
pub(crate) use cma_core_store::agent_lifecycle_operations::claims::LifecycleTakeover;
use cma_core_store::agent_lifecycle_operations::{
    claims::{claim_snapshot, holds_claim, seal_claim, LostClaims, OperationClaims},
    OperationFields,
};
use mongodb::bson::Document;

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
            fields: LifecycleRecord::fields,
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
    /// The fields that the custody and the replay of the operation read.
    pub(super) fn fields(&self) -> OperationFields<'_> {
        OperationFields {
            id: &self.id,
            schema_version: self.document_schema_version,
            shard_id: self.shard_id,
            status: &self.status,
            claim: self.op_lease.as_ref(),
            lease_token: self.lease_token.as_deref(),
            events: &self.events,
            saved_digest: self.payload_sha256.as_deref(),
        }
    }

    pub(in crate::store) fn claim_snapshot_filter(&self) -> Document {
        claim_snapshot(self.fields())
    }

    pub(in crate::store) fn matches_token(&self, token: &str) -> bool {
        holds_claim(self.fields(), token, claim_identity(token))
    }
}
