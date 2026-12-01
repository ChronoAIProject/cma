//! Majority-visible leases and immutable provider identities for cold-pool retirement.
use futures_util::TryStreamExt;
use layer2_core::StoreError;
use layer3_adapter::agent_sandbox::NativePoolBinding;
use mongodb::{
    bson::{self, doc, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{
    durability::majority_collection,
    sandbox_mongo::{commit_transaction, is_duplicate_key, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};

mod dependencies;
mod journal;
mod mutation_mode;
pub(crate) mod rollback;
pub(crate) use dependencies::{same_image, Hold, ReleaseUnsettled};
pub(crate) use mutation_mode::MutationMode;

pub(super) const COLLECTION: &str = "native_cold_pool_retirements";
const VERSION: i64 = 1;
const LEASE_MS: i64 = 90_000;
const RETRY_MS: i64 = 60_000;
const SWEEP_INTERVAL_MS: i64 = 300_000;

pub(crate) struct MongoColdPoolRetirements {
    rows: Collection<Document>,
    database: Database,
    deployment: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SweepLease {
    #[serde(rename = "_id")]
    id: Document,
    document_schema_version: i64,
    lease_owner: String,
    generation: i64,
    lease_started_at: DateTime,
    #[serde(default)]
    pub(crate) after_pool: Option<String>,
}

impl SweepLease {
    pub(crate) fn started_at_seconds(&self) -> i64 {
        self.lease_started_at.timestamp_millis() / 1000
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Marking,
    Removing,
    Complete,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Retirement {
    #[serde(rename = "_id")]
    id: Document,
    document_schema_version: i64,
    lease_generation: i64,
    lease_owner: String,
    #[serde(skip)]
    sweep: Option<SweepLease>,
    #[serde(skip)]
    stored_binding: Document,
    lease_until: DateTime,
    pub(crate) phase: Phase,
    pub(crate) binding: NativePoolBinding,
}

impl MongoColdPoolRetirements {
    pub(crate) fn open(database: &Database, deployment: &str) -> Self {
        Self {
            rows: majority_collection(database, COLLECTION),
            database: database.clone(),
            deployment: deployment.into(),
        }
    }

    #[cfg(test)]
    pub(crate) async fn claim_sweep(&self) -> Result<Option<SweepLease>, StoreError> {
        self.claim_sweep_for("fixture-member").await
    }

    pub(crate) async fn claim_sweep_for(
        &self,
        member_instance_id: &str,
    ) -> Result<Option<SweepLease>, StoreError> {
        if member_instance_id.is_empty() {
            return Err(malformed());
        }
        let id = doc! {"deployment": &self.deployment, "leader": true};
        // Create the singleton without an expiry predicate so the later
        // update can use server time and return a row only to the winner.
        match self
            .rows
            .update_one(
                doc! {"_id": &id},
                doc! {"$setOnInsert": {"document_schema_version": VERSION, "generation": 0_i64}},
            )
            .upsert(true)
            .await
        {
            Ok(_) => {}
            Err(error) if is_duplicate_key(&error) => {}
            Err(_) => return Err(unavailable("initialize cold pool sweep")),
        }
        let row = self
            .rows
            .find_one_and_update(
                doc! {
                "_id": &id,
                "document_schema_version": VERSION,
                "$expr": {"$and": [
                    {"$in": [{"$type": "$document_schema_version"}, ["int", "long"]]},
                    {"$in": [{"$type": "$generation"}, ["int", "long"]]},
                    {"$lt": ["$generation", i64::MAX]},
                    {"$or": [
                        {"$and": [
                            {"$eq": ["$generation", 0_i64]},
                            {"$eq": [{"$type": "$lease_owner"}, "missing"]},
                            {"$eq": [{"$type": "$lease_started_at"}, "missing"]},
                            {"$eq": [{"$type": "$lease_until"}, "missing"]},
                            {"$eq": [{"$type": "$due_at"}, "missing"]},
                        ]},
                        {"$and": [
                            {"$gt": ["$generation", 0_i64]},
                            {"$eq": [{"$type": "$lease_owner"}, "string"]},
                            {"$ne": ["$lease_owner", ""]},
                            {"$eq": [{"$type": "$lease_started_at"}, "date"]},
                            {"$eq": [{"$type": "$lease_until"}, "date"]},
                            {"$eq": [{"$type": "$due_at"}, "date"]},
                            {"$lte": ["$lease_until", "$$NOW"]},
                            {"$lte": ["$due_at", "$$NOW"]},
                        ]},
                    ]},
                ]}},
                vec![doc! {"$set": {
                    "lease_owner":{"$literal":member_instance_id},
                    "generation":{"$add":["$generation",1_i64]},
                    "lease_started_at":"$$NOW",
                    "lease_until":{"$add":["$$NOW",LEASE_MS]},
                    "due_at":{"$add":["$$NOW",SWEEP_INTERVAL_MS]},
                }}],
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| unavailable("claim cold pool sweep"))?;
        let Some(row) = row else { return Ok(None) };
        let lease: SweepLease = bson::deserialize_from_document(row).map_err(|_| malformed())?;
        if lease.id != id
            || lease.lease_owner != member_instance_id
            || lease.document_schema_version != VERSION
            || lease.generation < 1
        {
            return Err(malformed());
        }
        Ok(Some(lease))
    }

    pub(crate) async fn current(&self, lease: &SweepLease) -> Result<bool, StoreError> {
        self.rows
            .find_one(sweep_fence(lease))
            .projection(doc! {"_id":1})
            .await
            .map(|row| row.is_some())
            .map_err(|_| unavailable("verify cold pool sweep lease"))
    }

    pub(crate) async fn advance(
        &self,
        lease: &SweepLease,
        after_pool: Option<&str>,
    ) -> Result<(), StoreError> {
        let result = self
            .rows
            .update_one(sweep_fence(lease), doc! {"$set":{"after_pool":after_pool}})
            .await
            .map_err(|_| unavailable("save cold pool discovery cursor"))?;
        if result.matched_count != 1 {
            return Err(unavailable("cold pool sweep lease expired"));
        }
        Ok(())
    }

    pub(crate) async fn due(
        &self,
        lease: &SweepLease,
        limit: i64,
        mode: &MutationMode,
    ) -> Result<Vec<NativePoolBinding>, StoreError> {
        let Some(mut filter) = mode.due_filter() else {
            return Ok(Vec::new());
        };
        filter.extend(doc! {
            "_id.deployment": &self.deployment,
            "phase": {"$ne":"complete"}, "due_at": {"$lte":lease.lease_started_at},
        });
        let mut cursor = self
            .rows
            .find(filter)
            .sort(doc! {"due_at":1,"_id":1})
            .limit(limit)
            .await
            .map_err(|_| unavailable("read due cold pool retirements"))?;
        let mut due = Vec::new();
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| unavailable("page due cold pool retirements"))?
        {
            due.push(self.decode(row)?.binding);
        }
        Ok(due)
    }

    pub(crate) async fn claim_retirement(
        &self,
        lease: &SweepLease,
        binding: &NativePoolBinding,
    ) -> Result<Option<Retirement>, StoreError> {
        self.retirement_write(lease, async |session| {
            let id = self.identity(binding);
            let deadline = lease
                .lease_started_at
                .timestamp_millis()
                .checked_add(LEASE_MS)
                .map(DateTime::from_millis)
                .ok_or_else(malformed)?;
            let claim = doc! {
                "lease_owner": &lease.lease_owner,
                "lease_generation": lease.generation,
                "lease_until": deadline,
            };
            let row = self
                .rows
                .find_one(doc! {"_id": &id})
                .session(&mut *session)
                .await
                .map_err(|_| unavailable("read cold pool retirement"))?;
            let retired = if let Some(row) = row {
                let observed = self.decode(row)?;
                if observed.binding != *binding {
                    return Err(malformed());
                }
                if observed.phase == Phase::Complete
                    || observed.lease_generation > lease.generation
                    || (observed.lease_generation == lease.generation
                        && observed.lease_owner != lease.lease_owner)
                {
                    return Ok(None);
                }
                self.rows
                    .find_one_and_update(
                        doc! {"_id": &id, "$expr": {"$lte": ["$due_at", "$$NOW"]}},
                        doc! {"$set": claim},
                    )
                    .session(session)
                    .return_document(ReturnDocument::After)
                    .await
                    .map_err(|_| unavailable("claim existing cold pool retirement"))?
            } else {
                let mut seed = doc! {
                    "_id": &id, "document_schema_version": VERSION,
                    "binding": bson::serialize_to_document(binding).map_err(|_| malformed())?,
                    "phase": "marking", "due_at": lease.lease_started_at,
                    "journal_version": 1_i64, "mutation_attempts": [],
                };
                seed.extend(claim);
                match self.rows.insert_one(&seed).session(session).await {
                    Ok(_) => Some(seed),
                    Err(error) if is_duplicate_key(&error) => return Ok(None),
                    Err(_) => return Err(unavailable("initialize cold pool retirement")),
                }
            };
            retired
                .map(|row| {
                    let mut row = self.decode(row)?;
                    row.sweep = Some(lease.clone());
                    Ok(row)
                })
                .transpose()
        })
        .await
    }

    pub(crate) async fn record(
        &self,
        row: &Retirement,
        phase: Phase,
        defer: bool,
    ) -> Result<bool, StoreError> {
        let lease = row.sweep.as_ref().ok_or_else(malformed)?;
        let advance = phase != row.phase;
        let phase = bson::serialize_to_bson(&phase).map_err(|_| malformed())?;
        let previous = bson::serialize_to_bson(&row.phase).map_err(|_| malformed())?;
        let mut filter = doc! {
            "_id": &row.id, "document_schema_version": VERSION, "phase": previous,
            "binding": &row.stored_binding,
            "lease_owner": &lease.lease_owner, "lease_generation": lease.generation,
            "$expr": {"$and": [
                {"$in": [{"$type": "$document_schema_version"}, ["int", "long"]]},
                {"$eq": [{"$type": "$phase"}, "string"]},
                {"$eq": [{"$type": "$binding"}, "object"]},
                {"$eq": [{"$type": "$lease_owner"}, "string"]},
                {"$in": [{"$type": "$lease_generation"}, ["int", "long"]]},
                {"$eq": [{"$type": "$lease_until"}, "date"]},
                {"$eq": ["$lease_until", row.lease_until]},
                {"$gt": ["$lease_until", "$$NOW"]},
                {"$eq": [{"$type": "$due_at"}, "date"]},
                {"$lte": ["$due_at", "$$NOW"]},
            ]},
        };
        if advance {
            filter.insert("pending_mutation", doc! {"$exists": false});
        }
        self.retirement_write(lease, async |session| {
            let result = self.rows.update_one(
                filter,
                vec![doc! {"$set": {
                    "phase": phase, "due_at": {"$add": ["$$NOW", if defer { RETRY_MS } else { 0 }]}
                }}],
            )
            .session(session)
            .await
            .map_err(|_| unavailable("advance cold pool retirement"))?;
            Ok((result.matched_count == 1).then_some(()))
        })
        .await
        .map(|result| result.is_some())
    }

    async fn retirement_write<T>(
        &self,
        lease: &SweepLease,
        write: impl AsyncFnOnce(&mut ClientSession) -> Result<Option<T>, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let mut session = self
            .rows
            .client()
            .start_session()
            .await
            .map_err(|_| unavailable("open cold pool retirement transaction"))?;
        start_transaction(&mut session)
            .await
            .map_err(|_| unavailable("start cold pool retirement transaction"))?;
        // Taking the sweep row's write lock serializes retirement updates with takeover.
        let fence = self
            .rows
            .update_one(sweep_fence(lease), doc! {"$inc": {"journal_serial": 1_i64}})
            .session(&mut session)
            .await
            .map_err(|_| unavailable("fence cold pool retirement transaction"));
        let outcome = match fence {
            Ok(result) if result.modified_count == 1 => write(&mut session).await,
            Ok(_) => Ok(None),
            Err(error) => Err(error),
        };
        if matches!(outcome, Ok(Some(_))) {
            return match commit_transaction(&mut session).await {
                CommitOutcome::Committed => outcome,
                _ => Err(unavailable("confirm cold pool retirement transaction")),
            };
        }
        let _ = session.abort_guarded().await;
        outcome
    }

    fn identity(&self, binding: &NativePoolBinding) -> Document {
        doc! {"deployment":&self.deployment, "config_sha256":&binding.config_sha256, "pool_uid":&binding.uid}
    }

    fn decode(&self, row: Document) -> Result<Retirement, StoreError> {
        for key in ["document_schema_version", "lease_generation"] {
            if !matches!(
                row.get(key),
                Some(bson::Bson::Int32(_) | bson::Bson::Int64(_))
            ) {
                return Err(malformed());
            }
        }
        row.get_datetime("lease_until").map_err(|_| malformed())?;
        row.get_datetime("due_at").map_err(|_| malformed())?;
        let binding = row
            .get_document("binding")
            .map_err(|_| malformed())?
            .clone();
        let mut row: Retirement = bson::deserialize_from_document(row).map_err(|_| malformed())?;
        if row.document_schema_version != VERSION
            || row.lease_generation < 1
            || row.lease_owner.is_empty()
            || row.id != self.identity(&row.binding)
        {
            return Err(malformed());
        }
        row.stored_binding = binding;
        Ok(row)
    }
}

fn malformed() -> StoreError {
    StoreError::Malformed("invalid cold pool retirement authority".into())
}

fn sweep_fence(lease: &SweepLease) -> Document {
    // The journal uses this exact claim when it first issues a provider key.
    // A successor may settle that key from the journal under its own claim.
    doc! {
        "_id": &lease.id, "document_schema_version": VERSION,
        "lease_owner": &lease.lease_owner, "generation": lease.generation,
        "lease_started_at": lease.lease_started_at,
        "$expr": {"$and": [
            {"$in": [{"$type": "$document_schema_version"}, ["int", "long"]]},
            {"$eq": [{"$type": "$lease_owner"}, "string"]},
            {"$ne": ["$lease_owner", ""]},
            {"$gt": ["$generation", 0_i64]},
            {"$eq": [{"$type": "$due_at"}, "date"]},
            {"$in": [{"$type": "$generation"}, ["int", "long"]]},
            {"$eq": [{"$type": "$lease_started_at"}, "date"]},
            {"$eq": [{"$type": "$lease_until"}, "date"]},
            {"$gt": ["$lease_until", "$$NOW"]},
        ]},
    }
}

fn unavailable(action: &str) -> StoreError {
    StoreError::Unavailable(action.into())
}

#[cfg(test)]
pub(crate) mod tests;
