//! Account erasure authority and its append-only audit, independent of Sandboxes.
use futures_util::TryStreamExt;
use layer2_core::{account_deletion::*, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    Collection, Database,
};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::sync::Mutex;

mod completion_proof;
mod events;
mod indexes;
mod records;
mod requests;
#[cfg(test)]
mod snapshot_tests;
mod standing;
pub(in crate::store) mod standing_query_rules;
#[cfg(test)]
mod standing_query_test;
#[cfg(test)]
mod tests;
pub(in crate::store) mod trigger_erasure;
mod writes;

pub(crate) use standing_query_rules::RECORDS;
pub(crate) const EVENTS: &str = "account_deletion_events";
/// Erasure control state, keyed by receipt: never owner data, and removed by
/// the transaction that completes the receipt.
pub(crate) const PROGRESS: &str = "account_erasure_progress";
/// The identity-free drain evidence each completed receipt commits.
pub(crate) const DRAIN_EVIDENCE: &str = "account_erasure_drain_evidence";
pub(super) use completion_proof::{completion_sha256, COMPLETION_SHA256};
use events::event_document;
pub(in crate::store) use indexes::prepare_admission_indexes;
pub(super) use records::read_record;
use records::{key_hash, record_document};

#[derive(Clone)]
pub(crate) struct MongoAccountDeletionStore {
    database: Database,
    records: Collection<Document>,
    events: Collection<Document>,
    recheck_scan: Arc<Mutex<writes::RecheckScan>>,
}
impl MongoAccountDeletionStore {
    #[cfg(test)]
    pub(in crate::store) async fn allow_next_recheck_scan(&self) {
        self.recheck_scan.lock().await.allow_next_scan();
    }

    /// The database this store and the erasure it records live in.
    pub(crate) fn database(&self) -> &Database {
        &self.database
    }

    pub(crate) fn from_database(database: &Database) -> Self {
        Self {
            database: database.clone(),
            records: super::durability::majority_collection(database, RECORDS),
            events: super::durability::majority_collection(database, EVENTS),
            recheck_scan: Arc::default(),
        }
    }
    pub(crate) async fn require_admission_schema(&self) -> Result<(), StoreError> {
        indexes::verify(self).await
    }
    #[cfg(test)]
    pub(crate) async fn open(database: &Database) -> Result<Self, StoreError> {
        super::sandbox_mongo::require_transaction_topology(database).await?;
        super::schema::initialize_collections(database, &[RECORDS, EVENTS, "sandbox_admissions"])
            .await?;
        let store = Self::from_database(database);
        prepare_admission_indexes(database).await.map_err(|error| {
            StoreError::Unavailable(format!("initialize account deletion indexes: {error}"))
        })?;
        Ok(store)
    }
    pub(crate) async fn active_hashes(&self) -> Result<BTreeSet<String>, AccountDeletionError> {
        let mut hashes = BTreeSet::new();
        if self
            .database
            .list_collection_names()
            .filter(doc! {"name":RECORDS})
            .await
            .map_err(driver)?
            .is_empty()
        {
            return Ok(hashes);
        }
        // Arrays need a separate branch and partial index: scalar equality also
        // matches array elements, and a general status index scans tombstones.
        let hints = [
            "account_deletions_active_subject",
            "account_deletions_status_subject",
            "account_deletions_array_status_subject",
        ];
        for (filter, hint) in erasing_filters().into_iter().zip(hints) {
            let mut cursor = self
                .records
                .find(filter)
                .hint(Hint::Name(hint.into()))
                .projection(doc! {"_id":0,"subject_hash":1,"active_subject_hash":1})
                .await
                .map_err(driver)?;
            while let Some(row) = cursor.try_next().await.map_err(driver)? {
                match records::active_hash(&row) {
                    Ok(hash) => {
                        hashes.insert(hash.into());
                    }
                    Err(error) => {
                        tracing::warn!(%error, "malformed account deletion snapshot marker");
                        if let Some(hash) = records::recover_subject_hash(&row) {
                            hashes.insert(hash.into());
                        }
                    }
                }
            }
        }
        Ok(hashes)
    }
    pub(crate) async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        standing::erasing(self, subject).await
    }
}
// formal: core — Translate the checked ordered clauses to the three indexed MongoDB queries. | store::account_deletions::standing_query_rules::erasing_clauses
fn erasing_filters() -> [Document; 3] {
    use standing_query_rules::Condition;
    standing_query_rules::erasing_clauses().map(|clause| {
        let predicate = match clause.condition {
            Condition::Exists => doc! {"$exists": true},
            Condition::NotEqual(value) => doc! {"$ne": value},
            Condition::HasType(value) => doc! {"$type": value},
        };
        let mut filter = Document::new();
        filter.insert(clause.field, predicate);
        filter
    })
}

// formal: core — Render the checked erasing conditions for the original subject hash. | store::account_deletions::standing_query_rules::erasing_clauses
fn subject_erasing_filter(subject: &SubjectId) -> Document {
    doc! {"subject_hash":subject_hash(subject),"$or":erasing_filters().to_vec()}
}

// formal: core — Render the checked subject, projection and bound with the same standing clauses. | MongoDB aggregation | One snapshot lookup using the original requested subject. | store::account_deletions::standing_query_rules::retirement_lookup
pub(in crate::store) fn retirement_erasing_lookup(owner: &SubjectId) -> Document {
    let hash = subject_hash(owner);
    let plan = standing_query_rules::retirement_lookup(&hash);
    let mut filter = Document::new();
    filter.insert(plan.subject_field, plan.subject_hash);
    filter.insert("$or", erasing_filters().to_vec());
    let mut projection = Document::new();
    projection.insert(plan.projected_field, 1);
    doc! {"$lookup": {
        "from": plan.source,
        "pipeline": [
            {"$match": filter},
            {"$project": projection},
            {"$limit": plan.limit},
        ],
        "as": plan.output,
    }}
}

#[async_trait::async_trait]
impl AccountDeletionStore for MongoAccountDeletionStore {
    async fn replay(
        &self,
        subject: &SubjectId,
        key: &str,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.records
            .find_one(doc! {"subject_hash":subject_hash(subject),"request_keys":key_hash(key)})
            .projection(doc! {"request_keys":0})
            .await
            .map_err(driver)?
            .map(read_record)
            .transpose()
    }
    async fn request(
        &self,
        subject: &SubjectId,
        key: &str,
        at: &str,
    ) -> Result<AccountDeletion, AccountDeletionError> {
        requests::request(self, subject, key, at).await
    }
    async fn active(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.records
            .find_one(doc! {"subject_hash":subject_hash(subject),"status":{"$ne":"completed"}})
            .projection(doc! {"request_keys":0})
            .await
            .map_err(driver)?
            .map(read_record)
            .transpose()
    }
    async fn latest(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.records
            .find_one(doc! {"subject_hash":subject_hash(subject)})
            .sort(doc! {"active_subject_hash":-1,"requested_at":-1,"_id":-1})
            .await
            .map_err(driver)?
            .map(read_record)
            .transpose()
    }
    async fn get(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.records
            .find_one(doc! {"_id":id.as_str()})
            .await
            .map_err(driver)?
            .map(read_record)
            .transpose()
    }
    // formal: no decision — Forward the explicit observation time to the blocked scan.
    async fn recheck_blocked(&self, now: &str) -> Result<(), AccountDeletionError> {
        writes::recheck_due(self, now).await
    }
    // formal: no decision — Forward the explicit claim time, holder and lease.
    async fn claim_due(
        &self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        writes::claim_due(self, holder, now, lease).await
    }
    async fn commit(
        &self,
        deletion: AccountDeletion,
        events: Vec<ErasureEvent>,
        expected_revision: u64,
        expected_lease_token: Option<&str>,
        checkpoint: Option<ErasureCheckpoint>,
    ) -> Result<(), AccountDeletionError> {
        writes::commit(
            self,
            deletion,
            events,
            expected_revision,
            None,
            expected_lease_token,
            checkpoint.as_ref(),
        )
        .await
    }
    async fn committed(
        &self,
        intended: &AccountDeletion,
        checkpoint: Option<&ErasureCheckpoint>,
    ) -> Result<bool, AccountDeletionError> {
        writes::committed(self, intended, checkpoint).await
    }
}
/// Read standing from the transaction snapshot. Fence the subject first only
/// when the caller requires serialization with account deletion.
pub(crate) async fn erasing_in_session(
    database: &Database,
    subject: &SubjectId,
    session: &mut mongodb::ClientSession,
) -> Result<bool, mongodb::error::Error> {
    database
        .collection::<Document>(RECORDS)
        .find_one(subject_erasing_filter(subject))
        .projection(doc! {"_id":1})
        .session(session)
        .await
        .map(|record| record.is_some())
}
/// Serialize a recipient grant or admission with account deletion before reading.
pub(crate) async fn fence_subject_in_session(
    database: &Database,
    subject: &SubjectId,
    session: &mut mongodb::ClientSession,
) -> Result<bool, mongodb::error::Error> {
    database.collection::<Document>("sandbox_admissions").update_one(
        doc!{"_id":subject.as_str()},
        doc!{"$inc":{"fence":1_i64},"$setOnInsert":{"document_schema_version":super::schema::DOCUMENT_SCHEMA_VERSION}},
    ).upsert(true).session(&mut *session).await?;
    erasing_in_session(database, subject, session).await
}
/// Serialize a standing observation with deletion. A delivery may be signed
/// again while a completed receipt still stands for a now-erased subject.
pub(crate) async fn fence_credit_standing_write(
    database: &Database,
    subject: &SubjectId,
    session: &mut mongodb::ClientSession,
) -> Result<bool, mongodb::error::Error> {
    if fence_subject_in_session(database, subject, session).await? {
        return Ok(false);
    }
    let completed = database.collection::<Document>(RECORDS)
        .find_one(doc! {"subject_hash": subject_hash(subject), "status": "completed"})
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some();
    if !completed {
        return Ok(true);
    }
    database.collection::<Document>(super::directory::USERS)
        .find_one(doc! {"_id": subject.as_str()})
        .projection(doc! {"_id": 1})
        .session(session)
        .await
        .map(|user| user.is_some())
}
fn driver(error: mongodb::error::Error) -> AccountDeletionError {
    AccountDeletionError::Store(format!("account deletion persistence: {error}"))
}
async fn backoff(attempt: usize, jitter: u64) {
    if attempt > 0 {
        let delay = (10_u64 << (attempt - 1).min(3)) + (jitter.rotate_left(attempt as u32) & 15);
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
}

#[async_trait::async_trait]
impl crate::auth::account_standing::SnapshotSource for MongoAccountDeletionStore {
    async fn active_hashes(&self) -> Result<BTreeSet<String>, AccountDeletionError> {
        MongoAccountDeletionStore::active_hashes(self).await
    }
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        MongoAccountDeletionStore::erasing(self, subject).await
    }
}
