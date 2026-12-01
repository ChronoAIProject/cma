//! Majority-visible leases and immutable provider identities for cold-pool retirement.
use futures_util::TryStreamExt;
use layer2_core::StoreError;
use layer3_adapter::agent_sandbox::NativePoolBinding;
use mongodb::{
    bson::{self, doc, DateTime, Document},
    options::ReturnDocument,
    Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{durability::majority_collection, sandbox_mongo::is_duplicate_key};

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

#[derive(Debug, Deserialize)]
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

    #[cfg(test)]
    pub(crate) async fn test_acquisition_dates(db: &Database) {
        let sweeps = Self::open(db, "fixture-cold-sweep");
        let first = sweeps.claim_sweep_for("fixture-a").await.unwrap().unwrap();
        let id = doc! {"_id": &first.id};
        let expired = DateTime::from_millis(0);
        let valid =
            doc! {"document_schema_version": VERSION, "lease_until": expired, "due_at": expired};
        for malformed in [
            doc! {"document_schema_version": [VERSION]},
            doc! {"lease_until": 0_i64},
            doc! {"lease_until": [expired]},
            doc! {"due_at": null},
            doc! {"due_at": "expired"},
        ] {
            let mut fields = valid.clone();
            fields.extend(malformed);
            sweeps
                .rows
                .update_one(id.clone(), doc! {"$set": &fields})
                .await
                .unwrap();
            let before = sweeps.rows.find_one(id.clone()).await.unwrap();
            assert!(sweeps.claim_sweep_for("fixture-b").await.unwrap().is_none());
            assert_eq!(sweeps.rows.find_one(id.clone()).await.unwrap(), before);
        }
        sweeps
            .rows
            .update_one(id, doc! {"$set": valid})
            .await
            .unwrap();
        let next = sweeps.claim_sweep_for("fixture-b").await.unwrap().unwrap();
        assert_eq!(next.generation, first.generation + 1);
        assert_eq!(next.lease_owner, "fixture-b");
        assert!(sweeps.current(&next).await.unwrap());
        assert!(!sweeps.current(&first).await.unwrap());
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
        if !self.current(lease).await? {
            return Ok(None);
        }
        let id = self.identity(binding);
        let encoded = bson::serialize_to_document(binding).map_err(|_| malformed())?;
        // A new sweep may transfer the row only after the old sweep expires.
        // The generation also fences a delayed update from an earlier owner.
        let row = self
            .rows
            .find_one_and_update(
                doc! {"_id":&id},
                vec![doc! {"$replaceWith":{"$cond":[
                    {"$and":[
                        {"$lte":[{"$ifNull":["$lease_generation",0_i64]},lease.generation]},
                        {"$ne":[{"$ifNull":["$phase","marking"]},"complete"]},
                        {"$lte":[{"$ifNull":["$due_at",DateTime::from_millis(0)]},"$$NOW"]},
                    ]},
                    {"$mergeObjects":["$$ROOT",{
                        "document_schema_version":{"$ifNull":["$document_schema_version",VERSION]},
                        "binding":{"$ifNull":["$binding",{"$literal":encoded}]},
                        "phase":{"$ifNull":["$phase","marking"]},
                        "due_at":{"$ifNull":["$due_at","$$NOW"]},
                        "lease_owner":{"$literal":&lease.lease_owner},
                        "lease_generation":lease.generation,
                        "lease_until":{"$add":[lease.lease_started_at,LEASE_MS]},
                    }, {"$cond":[
                        {"$eq":[{"$type":"$binding"},"missing"]},
                        {"journal_version":1_i64,"mutation_attempts":[]},
                        {},
                    ]}]},
                    "$$ROOT",
                ]}}],
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await;
        let row = match row {
            Ok(Some(row)) => self.decode(row)?,
            Err(error) if is_duplicate_key(&error) => return Ok(None),
            _ => return Err(unavailable("claim cold pool retirement")),
        };
        if row.binding != *binding {
            return Err(malformed());
        }
        Ok((row.lease_owner == lease.lease_owner
            && row.lease_generation == lease.generation
            && row.phase != Phase::Complete)
            .then_some(row))
    }

    pub(crate) async fn record(
        &self,
        row: &Retirement,
        phase: Phase,
        defer: bool,
    ) -> Result<bool, StoreError> {
        let advance = phase != row.phase;
        let phase = bson::serialize_to_bson(&phase).map_err(|_| malformed())?;
        let previous = bson::serialize_to_bson(&row.phase).map_err(|_| malformed())?;
        let mut filter = doc! {
            "_id": &row.id, "document_schema_version": VERSION, "phase":previous,
            "lease_owner": &row.lease_owner, "lease_generation":row.lease_generation,
            "$expr":{"$gt":["$lease_until","$$NOW"]},
        };
        if advance {
            filter.insert("pending_mutation", doc! {"$exists":false});
        }
        self.rows
            .update_one(
                filter,
                vec![doc! {"$set":{
                    "phase":phase,"due_at":{"$add":["$$NOW",if defer { RETRY_MS } else { 0 }]}
                }}],
            )
            .await
            .map(|result| result.matched_count == 1)
            .map_err(|_| unavailable("advance cold pool retirement"))
    }

    fn identity(&self, binding: &NativePoolBinding) -> Document {
        doc! {"deployment":&self.deployment, "config_sha256":&binding.config_sha256, "pool_uid":&binding.uid}
    }

    fn decode(&self, row: Document) -> Result<Retirement, StoreError> {
        let row: Retirement = bson::deserialize_from_document(row).map_err(|_| malformed())?;
        if row.document_schema_version != VERSION
            || row.lease_generation < 1
            || row.id != self.identity(&row.binding)
        {
            return Err(malformed());
        }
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
            {"$eq": [{"$type": "$lease_owner"}, "string"]},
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
