//! Bind abandoned refill recovery to the existing outbox and membership stores.

use crate::store::outbox_debts::DebtOriginExt as _;
use super::candidate::candidate;
use crate::store::{
    agent_ownership::MongoAgentOwnership,
    outbox_debts::{DebtPayload, Origin, OutboxDebtStore, WriterError, GUARD},
};
use cma_core_store::outbox_claim_storage::shard_scope;
use cma_sandbox_ops::{
    outbox_debt_claim::known_shards,
    outbox_refill_recovery::{recover_refills, RefillCandidate, RefillRecoveryPort},
    outbox_refill_rules::RefillPayload,
};
use futures_util::{stream::MapErr, TryStreamExt as _};
use layer2_core::{
    agent_ownership::OwnershipStore as _, warm_pool::SYSTEM_WARM_POOL_OWNER_ID,
    CompensationDebtKind,
};
use mongodb::{
    bson::{doc, Bson, Document},
    Cursor,
};

impl OutboxDebtStore {
    // formal: no decision — Forward the original outbox store, scope and callback to Sandbox Ops.
    pub(crate) async fn activate_abandoned_refills(
        &self,
        buckets: &[u16],
        local_member: &str,
        current: impl Fn(u16) -> bool,
        limit: u16,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        recover_refills(
            &RefillStore(self),
            buckets,
            local_member,
            current,
            limit,
            now_ms,
        )
        .await
    }
}

struct RefillStore<'a>(&'a OutboxDebtStore);

#[async_trait::async_trait]
impl RefillRecoveryPort for RefillStore<'_> {
    type Error = WriterError;
    type Filter = Document;
    type Registry = MongoAgentOwnership;
    type Row = Document;
    type Rows = MapErr<Cursor<Document>, fn(mongodb::error::Error) -> WriterError>;
    type Origin = Origin;

    // formal: no decision — Bind the original scoped query to MongoDB.
    fn filter(&self, buckets: &[u16], local_member: &str) -> Result<Document, WriterError> {
        known_shards(buckets)?;
        let mut filter = shard_scope(buckets);
        filter.extend(doc! {
            "status": GUARD.as_str(),
            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
            "owner_id": SYSTEM_WARM_POOL_OWNER_ID,
            "payload.is_prepared_refill": true,
            "attempts": 0_i64, "claim": {"$exists": false},
            "refill_creator": { "$type": "string", "$ne": local_member },
        });
        Ok(filter)
    }

    // formal: no decision — Read the original distinct creator field and preserve each row's shape.
    async fn creators(&self, filter: &Document) -> Result<Vec<Option<String>>, WriterError> {
        let creators = self
            .0
            .rows
            .distinct("refill_creator", filter.clone())
            .await?;
        Ok(creators
            .into_iter()
            .map(|value| match value {
                Bson::String(creator) => Some(creator),
                _ => None,
            })
            .collect())
    }

    // formal: no decision — Read the original membership store configuration.
    fn registry(&self) -> Result<MongoAgentOwnership, WriterError> {
        MongoAgentOwnership::open_existing(self.0.rows.client(), &self.0.rows.namespace().db)
            .map_err(|_| WriterError::Invalid("membership configuration"))
    }

    // formal: no decision — Use the same membership expiry read and preserve its successful value.
    async fn expiry_confirmed(
        &self,
        registry: &MongoAgentOwnership,
        creator: &str,
    ) -> Option<bool> {
        registry.member_expiry_confirmed(creator).await.ok()
    }

    // formal: no decision — Read the exact scoped MongoDB cursor with the confirmed creator set and batch size.
    async fn rows(
        &self,
        mut filter: Document,
        departed: Vec<String>,
        limit: u16,
    ) -> Result<Self::Rows, WriterError> {
        filter.insert("refill_creator", doc! {"$in": departed});
        let cursor = self.0.rows.find(filter).batch_size(u32::from(limit)).await?;
        Ok(cursor.map_err(WriterError::from))
    }

    // formal: no decision — Project the same parsed debt candidate and original payload tag.
    fn candidate(&self, row: &Document) -> Result<RefillCandidate<Origin>, WriterError> {
        let guard = candidate(row)?;
        let payload = match guard.payload {
            DebtPayload::PoolClaimCleanup(payload) => RefillPayload::PoolClaim {
                prepared: payload.is_prepared_refill,
                claim_key: payload.claim_key,
            },
            _ => RefillPayload::Other,
        };
        Ok(RefillCandidate {
            debt_key: guard.debt_key,
            shard: guard.shard_id,
            origin: guard.origin,
            payload,
        })
    }

    // formal: no decision — Borrow the exact stored creator string.
    fn creator<'a>(&self, row: &'a Document) -> Option<&'a str> {
        row.get_str("refill_creator").ok()
    }

    // formal: no decision — Derive the same claim key from the original origin.
    fn claim_key(&self, origin: &Origin) -> String {
        origin.key_tree().pool_claim_lease_key().as_str().to_owned()
    }

    // formal: no decision — Call the original MongoDB activation transaction with the same debt key and clock.
    async fn activate(&self, debt_key: &str, now_ms: i64) -> Result<(), WriterError> {
        self.0.activate_abandoned_refill(debt_key, now_ms).await
    }
}
