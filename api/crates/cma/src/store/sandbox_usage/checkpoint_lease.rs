//! A single server-clock lease controls both periodic meter lanes.
use super::*;
use crate::store::account_erasure::sandbox_claims;
use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use mongodb::{bson::DateTime, options::ReturnDocument, Collection};

pub(in crate::store) const COLLECTION: &str = "sandbox_usage_checkpoint_leases_v1";
const LEASE_MS: i64 = 30_000;
pub(super) const RENEW_SECONDS: u64 = 10;

#[derive(Debug)]
pub(super) struct CheckpointLease {
    pub(super) id: String,
    holder: String,
    generation: i64,
    pub(super) observed_at: DateTime,
}

fn unavailable(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("usage checkpoint lease unavailable".into())
}

fn malformed() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid usage checkpoint lease".into())
}

pub(super) fn collection(store: &MongoSandboxStore) -> Collection<Document> {
    crate::store::durability::majority_collection(
        &store.client.database(&store.sandboxes.namespace().db),
        COLLECTION,
    )
}

fn shape() -> Vec<Document> {
    vec![
        doc! {"$eq":[{"$type":"$holder"},"string"]},
        doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]},
        doc! {"$eq":[{"$type":"$lease_until"},"date"]},
        doc! {"$eq":[{"$type":"$next_due_at"},"date"]},
        doc! {"$eq":[{"$type":"$last_checkpoint_at"},"date"]},
    ]
}

impl CheckpointLease {
    fn filter(&self) -> Document {
        let mut predicates = shape();
        predicates.push(doc! {"$gt":["$lease_until","$$NOW"]});
        doc! {
            "_id":&self.id,"holder":&self.holder,"lease_generation":self.generation,
            "$expr":{"$and":predicates},
        }
    }

    pub(super) async fn claim(
        store: &MongoSandboxStore,
        id: &str,
        holder: &str,
        cadence_seconds: u64,
    ) -> Result<Option<Self>, SandboxStoreError> {
        let leases = collection(store);
        let mut predicates = shape();
        let delay = cadence_ms(cadence_seconds)?;
        predicates.extend([
            doc! {"$lte":["$lease_until","$$NOW"]},
            // A move into a faster lane may advance the deadline, but it
            // cannot open another claim during the old lease or within the
            // faster lane's checkpoint interval.
            doc! {"$lte":[{"$min":["$next_due_at",{"$add":["$last_checkpoint_at",delay]}]},"$$NOW"]},
        ]);
        let claim_filter = doc! {
            "_id":id,"lease_generation":{"$gte":0_i64,"$lt":i64::MAX-1},
            "$expr":{"$and":predicates},
        };
        // Existing leases, including an unexpired lease held by this member,
        // must satisfy the same due predicate before another claim.
        let claim = || {
            leases
                .find_one_and_update(
                    claim_filter.clone(),
                    vec![doc! {"$set":{
                        "holder":{"$literal":holder},
                        "lease_generation":{"$add":["$lease_generation",1_i64]},
                        "lease_until":{"$add":["$$NOW",LEASE_MS]},
                    }}],
                )
                .return_document(ReturnDocument::After)
        };
        let row = if let Some(row) = claim().await.map_err(unavailable)? {
            Some(row)
        } else {
            if let Some(existing) = leases
                .find_one(doc! {"_id":id})
                .await
                .map_err(unavailable)?
            {
                if validate_row(&existing)? >= i64::MAX - 1 {
                    return Err(malformed());
                }
                return Ok(None);
            }
            if !initialize_lease(store, id).await? {
                return Ok(None);
            }
            claim().await.map_err(unavailable)?
        };
        row.map(|row| {
            let generation = validate_row(&row)?;
            let expires = row.get_datetime("lease_until").map_err(|_| malformed())?;
            let observed_at = expires
                .timestamp_millis()
                .checked_sub(LEASE_MS)
                .ok_or_else(malformed)?;
            Ok(Self {
                id: id.into(),
                holder: holder.into(),
                generation,
                observed_at: DateTime::from_millis(observed_at),
            })
        })
        .transpose()
    }

    pub(super) async fn renew(&self, store: &MongoSandboxStore) -> Result<(), SandboxStoreError> {
        let updated = collection(store)
            .update_one(
                self.filter(),
                vec![doc! {"$set":{"lease_until":{"$add":["$$NOW",LEASE_MS]}}}],
            )
            .await
            .map_err(unavailable)?;
        if updated.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    pub(super) async fn require_current(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<(), TransactionEventError> {
        let current = collection(store)
            .find_one(self.filter())
            .projection(doc! {"_id":1})
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if current.is_none() {
            return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }

    /// The successful checkpoint and its next due time must share one commit.
    /// This also fences a claimant whose interval ended during the transaction.
    pub(super) async fn finish(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        cadence_seconds: u64,
    ) -> Result<(), TransactionEventError> {
        let delay = cadence_ms(cadence_seconds).map_err(TransactionEventError::Domain)?;
        let next_due = self
            .observed_at
            .timestamp_millis()
            .checked_add(delay)
            .map(DateTime::from_millis)
            .ok_or_else(|| TransactionEventError::Domain(malformed()))?;
        let updated = collection(store)
            .update_one(
                self.filter(),
                vec![doc! {"$set":{
                    "lease_until":"$$NOW","last_checkpoint_at":self.observed_at,
                    "next_due_at":next_due,
                }}],
            )
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if updated.matched_count != 1 {
            return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}

/// Initial lease insertion shares the parent write fence, so a stale scan
/// cannot recreate an orphan after account erasure has claimed the Sandbox.
async fn initialize_lease(store: &MongoSandboxStore, id: &str) -> Result<bool, SandboxStoreError> {
    let leases = collection(store);
    let epoch = DateTime::from_millis(0);
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let inserted = async {
            if leases
                .find_one(doc! {"_id":id})
                .session(&mut session)
                .await?
                .is_some()
            {
                return Ok::<_, mongodb::error::Error>(true);
            }
            let parent = store
                .sandboxes
                .update_one(
                    sandbox_claims::without_claim(doc! {"_id":id}),
                    doc! {"$inc":{"runtime_usage_write_guard":1_i64}},
                )
                .session(&mut session)
                .await?;
            if parent.matched_count != 1 {
                return Ok(false);
            }
            leases
                .insert_one(doc! {
                    "_id":id,"holder":"","lease_generation":0_i64,
                    "lease_until":epoch,"next_due_at":epoch,"last_checkpoint_at":epoch,
                })
                .session(&mut session)
                .await?;
            Ok(true)
        }
        .await;
        match inserted {
            Ok(false) => {
                let _ = session.abort_guarded().await;
                return Ok(false);
            }
            Err(error) if is_transient(&error) || is_duplicate_key(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(unavailable(error));
            }
            Ok(true) => {}
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(true),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error))
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}

fn validate_row(row: &Document) -> Result<i64, SandboxStoreError> {
    let generation = row
        .get_i64("lease_generation")
        .or_else(|_| row.get_i32("lease_generation").map(i64::from))
        .map_err(|_| malformed())?;
    if generation < 0
        || generation == i64::MAX
        || row.get_str("holder").is_err()
        || ["lease_until", "next_due_at", "last_checkpoint_at"]
            .iter()
            .any(|field| row.get_datetime(field).is_err())
    {
        return Err(malformed());
    }
    Ok(generation)
}

fn cadence_ms(seconds: u64) -> Result<i64, SandboxStoreError> {
    seconds
        .checked_mul(1000)
        .and_then(|millis| i64::try_from(millis).ok())
        .filter(|delay| (60_000..=300_000).contains(delay))
        .ok_or_else(malformed)
}
