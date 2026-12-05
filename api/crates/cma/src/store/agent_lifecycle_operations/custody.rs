//! Custody for the outer Agent Create operation.
use super::*;
use mongodb::bson::Document;
use mongodb::options::{ReadConcern, ReadPreference};

use crate::store::agent_ownership::terminated_incarnation_filter;

#[derive(Debug)]
pub(crate) struct LifecycleTakeover {
    pub(crate) id: String,
    pub(crate) holder: String,
    pub(crate) shard_id: Option<u16>,
    status: String,
    fence: i64,
    token: String,
}

impl LifecycleTakeover {
    fn from_record(record: LifecycleRecord) -> Result<Self, StoreError> {
        let claim = record.op_lease.as_ref().ok_or_else(invalid_claim)?;
        let holder = claim.get_str("holder").map_err(|_| invalid_claim())?;
        let fence = claim.get_i64("op_fence").map_err(|_| invalid_claim())?;
        let token = record.lease_token.ok_or_else(invalid_claim)?;
        if fence <= 0 || token != format!("claim:{holder}:{fence}") {
            return Err(invalid_claim());
        }
        Ok(Self {
            id: record.id,
            holder: holder.into(),
            shard_id: record.shard_id,
            status: record.status,
            fence,
            token,
        })
    }
}

fn invalid_claim() -> StoreError {
    StoreError::Malformed("invalid member-owned lifecycle claim".into())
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
        // Early takeover is reserved for incarnation-owned claims. Prior
        // versions' claims remain eligible through their stored expiry.
        let filter = if connection_wait {
            doc! { "status": "waiting_for_connection", "$expr": due_or_unset("retry_at") }
        } else {
            doc! { "$or": [
                { "status": "queued", "$expr": due_or_unset("retry_at") },
                { "status": { "$in": ["running", "ready"] }, "$expr": due_or_unset("lease_expires_at") },
            ] }
        };
        self.claim_matching(id, member, filter).await
    }

    pub(crate) async fn discover_lost_claims(
        &self,
        live_members: Vec<String>,
        buckets: &[u16],
        include_unsharded: bool,
    ) -> Result<Vec<LifecycleTakeover>, StoreError> {
        let buckets: Vec<_> = buckets.iter().copied().map(i32::from).collect();
        let shard = doc! { "shard_id": { "$in": buckets } };
        let mut filter = doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "status": { "$in": ["running", "ready"] },
            "op_lease.member_bound": true,
            "op_lease.holder": { "$type": "string", "$nin": live_members },
            "$or": [shard, doc! { "$and": [
                { "shard_id": Bson::Null },
                { "$expr": { "$literal": include_unsharded } },
            ] }],
        };
        let holders = self
            .operations
            .distinct("op_lease.holder", filter.clone())
            .await
            .map_err(driver)?;
        if holders.is_empty() {
            return Ok(Vec::new());
        }
        let mut termination = terminated_incarnation_filter();
        termination.insert("_id", doc! { "$in": holders });
        let holders: Vec<String> = self
            .member_rows()
            .find(termination)
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(driver)?
            .map_ok(|row| row.get_str("_id").ok().map(str::to_owned))
            .try_filter_map(|holder| async { Ok(holder) })
            .try_collect()
            .await
            .map_err(driver)?;
        if holders.is_empty() {
            return Ok(Vec::new());
        }
        filter.insert("op_lease.holder", doc! { "$in": holders });
        let mut rows = self
            .operations
            .find(filter)
            .sort(doc! { "created_at": 1, "_id": 1 })
            .limit(DISCOVERY_BATCH as i64)
            .await
            .map_err(driver)?;
        let mut candidates = Vec::new();
        while let Some(record) = rows.try_next().await.map_err(driver)? {
            match LifecycleTakeover::from_record(record) {
                Ok(candidate) => candidates.push(candidate),
                Err(error) => tracing::warn!(%error, "Ignoring malformed lifecycle takeover claim"),
            }
        }
        Ok(candidates)
    }

    /// Compare all of the terminated incarnation's custody even if its
    /// fallback lease is still live.
    pub(crate) async fn take_over_verified_lifecycle(
        &self,
        previous: &LifecycleTakeover,
        successor: &str,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        if previous.holder == successor || previous.fence == i64::MAX {
            return Err(invalid_claim());
        }
        let mut termination = terminated_incarnation_filter();
        termination.insert("_id", &previous.holder);
        let terminated = self
            .member_rows()
            .find_one(termination)
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(driver)?;
        if terminated.is_none() {
            return Ok(None);
        }
        let claimed = self
            .claim_matching(
                &previous.id,
                successor,
                doc! {
                    "status": &previous.status,
                    "shard_id": previous.shard_id.map(i32::from),
                    "op_lease.member_bound": true,
                    "op_lease.holder": &previous.holder,
                    "op_lease.op_fence": previous.fence,
                    "lease_token": &previous.token,
                },
            )
            .await?;
        let outcome = if claimed.is_some() {
            "applied"
        } else {
            "superseded"
        };
        metrics::counter!("cma_agent_lifecycle_takeover_total", "outcome" => outcome).increment(1);
        if claimed.is_some() {
            tracing::info!(operation_id = %previous.id, previous_fence = previous.fence,
                "Took over Agent lifecycle after confirmed AM incarnation loss");
        }
        Ok(claimed)
    }

    pub(crate) async fn confirm_claim(&self, lease: &LifecycleLease) -> Result<(), StoreError> {
        if self
            .operations
            .find_one(lease.filter())
            .projection(doc! { "_id": 1 })
            .await
            .map_err(driver)?
            .is_some()
        {
            Ok(())
        } else {
            Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1,
            })
        }
    }

    fn member_rows(&self) -> Collection<Document> {
        self.canary_database()
            .collection(crate::store::agent_ownership::MEMBERS)
    }

    async fn claim_matching(
        &self,
        id: &str,
        member: &str,
        mut filter: mongodb::bson::Document,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        if member.is_empty() {
            return Err(invalid_claim());
        }
        filter.insert("_id", id);
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        // Retained documents may lack a fence. Preserve their attempts as the
        // lower bound when importing them into the fenced claim protocol.
        let prior_fence = if let Ok(fence) = filter.get_i64("op_lease.op_fence") {
            Bson::Int64(fence)
        } else {
            filter.insert("op_lease.op_fence", doc! { "$not": { "$gte": i64::MAX } });
            Bson::Document(doc! { "$max": [
                { "$ifNull": ["$op_lease.op_fence", 0_i64] },
                { "$ifNull": ["$attempts", 0_i64] },
            ] })
        };
        let update = vec![
            doc! { "$set": {
                "attempts": { "$add": [{ "$ifNull": ["$attempts", 0_i64] }, 1_i64] },
                "op_lease": {
                    "holder": { "$literal": member },
                    "member_bound": true,
                    "op_fence": { "$add": [prior_fence, 1_i64] },
                },
            } },
            doc! { "$set": {
                "status": "running",
                "updated_at": "$$NOW",
                "lease_expires_at": { "$add": ["$$NOW", LEASE.as_millis() as i64] },
                "lease_token": { "$concat": ["claim:", { "$literal": member }, ":", { "$toString": "$op_lease.op_fence" }] },
                "connection": Bson::Null,
                "retry_at": Bson::Null,
            } },
        ];
        self.operations
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await
            .map_err(driver)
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
    let mut filter = crate::store::creation_outcomes::publication::live_claim(operation_id, token);
    filter.insert("owner", owner);
    database
        .collection::<Document>(COLLECTION)
        .update_one(
            filter,
            doc! { "$inc": { "creation_publication_fence": 1_i64 } },
        )
        .session(session)
        .await
        .map(|result| result.matched_count == 1)
}

impl LifecycleRecord {
    pub(in crate::store) fn claim_snapshot_filter(&self) -> Document {
        doc! {
            "status": &self.status,
            "op_lease": self.op_lease.clone().map(Bson::Document).unwrap_or(Bson::Null),
            "lease_token": self.lease_token.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        }
    }

    pub(in crate::store) fn matches_token(&self, token: &str) -> bool {
        use crate::store::creation_outcomes::publication::claim_identity;
        let Some((holder, fence)) = claim_identity(token) else {
            return false;
        };
        self.lease_token.as_deref() == Some(token)
            && self.op_lease.as_ref().is_some_and(|lease| {
                lease.get_str("holder").ok() == Some(holder)
                    && lease.get_i64("op_fence").ok() == Some(fence)
            })
    }
}
