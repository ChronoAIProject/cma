use super::{bucket_filter, candidate::candidate};
use crate::store::outbox_debts::{DebtPayload, OutboxDebtStore, WriterError, GUARD};
use cma_sandbox_ops::outbox_debt_rules::refill_guard;
use futures_util::StreamExt as _;
use layer2_core::CompensationDebtKind;
use mongodb::bson::{doc, Bson};

impl OutboxDebtStore {
    /// A fresh refill guard names the registered AM that may still be using it.
    /// Membership expiry is irreversible for that exact process incarnation.
    pub(crate) async fn activate_abandoned_refills(
        &self,
        buckets: &[u16],
        local_member: &str,
        current: impl Fn(u16) -> bool,
        limit: u16,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        use crate::store::agent_ownership::MongoAgentOwnership;
        use layer2_core::{
            agent_ownership::OwnershipStore as _, warm_pool::SYSTEM_WARM_POOL_OWNER_ID,
        };

        if buckets.is_empty() || limit == 0 {
            return Ok(());
        }
        let mut filter = bucket_filter(buckets)?;
        filter.extend(doc! {
            "status": GUARD.as_str(),
            "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
            "owner_id": SYSTEM_WARM_POOL_OWNER_ID,
            "payload.is_prepared_refill": true,
            "attempts": 0_i64, "claim": {"$exists": false},
            "refill_creator": { "$type": "string", "$ne": local_member },
        });
        let creators = self.rows.distinct("refill_creator", filter.clone()).await?;
        if creators.is_empty() {
            return Ok(());
        }
        let membership =
            MongoAgentOwnership::open_existing(self.rows.client(), &self.rows.namespace().db)
                .map_err(|_| WriterError::Invalid("membership configuration"))?;
        let mut departed = Vec::new();
        for creator in creators {
            let Bson::String(id) = creator else { continue };
            // Registered incarnations are canonical UUIDs. A misspelling must
            // never turn a failed identity lookup into evidence of removal.
            if uuid::Uuid::try_parse(&id).is_ok_and(|uuid| uuid.to_string() == id)
                && matches!(membership.member_expiry_confirmed(&id).await, Ok(true))
            {
                departed.push(id);
            }
        }
        if departed.is_empty() {
            return Ok(());
        }
        filter.insert("refill_creator", doc! {"$in": departed});
        let mut rows = self.rows.find(filter).batch_size(u32::from(limit)).await?;
        let mut activated = 0;
        while let Some(row) = rows.next().await.transpose()? {
            let Ok(guard) = candidate(&row) else { continue };
            let (Some(origin), DebtPayload::PoolClaimCleanup(payload)) =
                (&guard.origin, &guard.payload)
            else {
                continue;
            };
            let creator = row.get_str("refill_creator").is_ok();
            let exact_claim = creator
                && payload.is_prepared_refill
                && origin.key_tree().pool_claim_lease_key().as_str() == payload.claim_key;
            let current_bucket = exact_claim && current(guard.shard_id);
            if !refill_guard(
                creator,
                payload.is_prepared_refill,
                exact_claim,
                current_bucket,
            ) {
                continue;
            }
            self.activate_abandoned_refill(&guard.debt_key, now_ms)
                .await?;
            activated += 1;
            if activated == limit {
                break;
            }
        }
        Ok(())
    }
}
