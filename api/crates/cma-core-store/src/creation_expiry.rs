//! Recovery scans for durable Sandbox creation outcomes.

use std::time::Duration;

use cma_kit_mongo::majority_collection;
use futures_util::TryStreamExt;
use layer2_core::{sandbox::store::CreationFence, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    Collection, Database,
};

use crate::DOCUMENT_SCHEMA_VERSION as VERSION;

pub mod rules;
use self::rules::{
    expired_creation_identity, expired_creation_settled, expired_unlinked_scan,
    failed_creation_evidence, failed_creation_scan_complete, failed_linked_scan,
};

pub struct CreationRecovery<'a> {
    pub database: &'a Database,
    pub records: &'a Collection<Document>,
    pub deployment: &'a str,
    pub epoch: &'a str,
    pub terminal_settlement: bool,
    pub io_budget: Duration,
    pub driver_error: fn(mongodb::error::Error) -> StoreError,
}

impl CreationRecovery<'_> {
    /// Older covered writers could commit Failed without settling their proof.
    /// Only the original linked pending proof can authorize this recovery.
    // formal: core — Execute the bounded indexed scan and settle each checked row through the existing publication owner. | creation_expiry::rules::failed_linked_scan
    pub async fn settle_failed_linked(
        &self,
        after: &mut Option<String>,
        operation_collection: &str,
        recover: impl AsyncFn(&Database, &SubjectId, &CreationFence, &str) -> Result<bool, StoreError>,
        operation_digest: fn(&str) -> String,
    ) -> Result<(), StoreError> {
        let Some(plan) = failed_linked_scan(self.terminal_settlement, self.epoch, after.as_deref())
        else {
            return Ok(());
        };
        let mut id_filter = doc! {"$regex":plan.id_format};
        if let Some(id) = plan.after {
            id_filter.insert(plan.after_operator, id);
        }
        let [operation_id, owner, creation_fence] = plan.projection;
        let mut candidates = majority_collection::<Document>(self.database, operation_collection)
            .find(
                doc! {"status":plan.status, "creation_fence.epoch":plan.epoch,
                "_id":id_filter, "document_schema_version":VERSION,
                "sandbox_id":null,"agent_id":null,"lease_token":null,"lease_expires_at":null},
            )
            .projection(doc! {operation_id:1,owner:1,creation_fence:1})
            .sort(doc! {(plan.sort):1})
            .hint(mongodb::options::Hint::Name(plan.hint.into()))
            .limit(plan.limit)
            .max_time(self.io_budget)
            .await
            .map_err(self.driver_error)?;
        let mut count = 0;
        while let Some(row) = candidates.try_next().await.map_err(self.driver_error)? {
            count += 1;
            let Ok(operation) = row.get_str("_id") else {
                continue;
            };
            *after = Some(operation.to_owned());
            let (Ok(owner), Ok(fence)) = (row.get_str("owner"), row.get_document("creation_fence"))
            else {
                continue;
            };
            let Ok(fence) =
                mongodb::bson::deserialize_from_document::<CreationFence>(fence.clone())
            else {
                continue;
            };
            if !failed_creation_evidence(
                owner,
                fence.record_id.as_bytes(),
                fence.generation.as_bytes(),
                self.epoch,
                &fence.epoch,
            ) {
                continue;
            }
            let settled = recover(self.database, &SubjectId::new(owner), &fence, operation).await?;
            if settled {
                tracing::info!(creation_proof = %fence.record_id, operation_id_sha256 = %operation_digest(operation), "Recovered terminal Sandbox creation evidence");
            }
        }
        if failed_creation_scan_complete(count) {
            *after = None;
        }
        Ok(())
    }

    /// A covered direct submission cannot link an operation or publish a Sandbox
    /// after its database-clock fence expires. Commit that terminal proof using
    /// the same row that both publication paths must update.
    // formal: core — Encode the database-clock scan and recheck the exact captured identity in the refusal update. | creation_expiry::rules::expired_unlinked_scan
    pub async fn settle_expired_unlinked(&self, expired_code: &str) -> Result<(), StoreError> {
        let Some(plan) =
            expired_unlinked_scan(self.terminal_settlement, self.deployment, self.epoch)
        else {
            return Ok(());
        };
        let (deadline_op, deadline_field, database_clock) = plan.deadline;
        let [id, owner, identity, generation] = plan.projection;
        let [sort_deadline, sort_id] = plan.sort;
        let [sandbox_operation, bootstrap_operation] = plan.operations;
        let filter = doc! {
            "_id":{"$regex":plan.id_format},
            "document_schema_version": VERSION,
            "deployment": plan.deployment,
            "epoch": plan.epoch,
            "state.kind": plan.state,
            "operation_id": {"$exists": false},
            "owner": {"$type":"string", "$ne":""},
            "identity": {"$regex":plan.id_format},
            "generation": {"$regex":plan.generation_format},
            "operation": {"$in":[sandbox_operation, bootstrap_operation]},
            "$expr": {"$and": [
                {"$eq": [{"$type": "$lease_until"}, "date"]},
                {"$eq": [{"$type": "$owner"}, "string"]},
                {"$eq": [{"$type": "$identity"}, "string"]},
                {"$eq": [{"$type": "$generation"}, "string"]},
                {deadline_op: [deadline_field, database_clock]},
            ]},
        };
        let mut candidates = self
            .records
            .find(filter.clone())
            .projection(doc! {id:1,owner:1,identity:1,generation:1})
            .sort(doc! {sort_deadline:1,sort_id:1})
            .limit(plan.limit)
            .max_time(self.io_budget)
            .await
            .map_err(self.driver_error)?;
        while let Some(row) = candidates.try_next().await.map_err(self.driver_error)? {
            let Some(row) = expired_creation_identity(
                row.get_str(id).ok(),
                row.get_str(owner).ok(),
                row.get_str(identity).ok(),
                row.get_str(generation).ok(),
            ) else {
                continue;
            };
            let mut exact = filter.clone();
            exact.insert(id, row.id);
            exact.insert(owner, row.owner);
            exact.insert(identity, row.identity);
            exact.insert(generation, row.generation);
            let result = self
                .records
                .update_one(
                    exact,
                    doc! {"$set":{"state":{"kind":"refused","code":expired_code}}},
                )
                .await
                .map_err(self.driver_error)?;
            if expired_creation_settled(result.matched_count) {
                tracing::info!(creation_proof = %row.id, "Recovered expired unlinked Sandbox creation evidence");
            }
        }
        Ok(())
    }
}
