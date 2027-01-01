//! Durable billing claim custody on the existing MongoDB usage collection.

use crate::{
    billing_exporter::Delivery,
    billing_lease::DELIVERY_LEASE_SECONDS,
    billing_store_rules::{billing_begin, billing_claim_write, billing_finish, FinishError},
    usage_record_codec,
};
use mongodb::{
    bson::{doc, Document},
    options::ReturnDocument,
    Collection,
};

pub enum BillingStorageError {
    Driver(mongodb::error::Error),
    Corrupt(String),
    Conflict,
}

pub struct BillingDeliveryStore<'a> {
    events: &'a Collection<Document>,
    version: i64,
}

impl<'a> BillingDeliveryStore<'a> {
    // formal: no decision — Borrow the existing collection and document schema version.
    pub fn new(events: &'a Collection<Document>, version: i64) -> Self {
        Self { events, version }
    }

    // formal: blocked — MongoDB selects one due row using scalar delivery and schema filters, both clocks and the bounded claim counter. | billing_storage::tests::billing_delivery_predicates_require_scalar_flags
    pub async fn claim_usage_delivery(
        &self,
        now: i64,
    ) -> Result<Option<Delivery>, BillingStorageError> {
        let attempts = doc! {"$ifNull":["$billing_attempts", 0_i64]};
        let next_attempt = doc! {"$add":[&attempts, 1_i64]};
        let row = self
            .events
            .find_one_and_update(
                pending_claim(now, self.version, &attempts),
                vec![doc! { "$set": {
                    "billing_claim": {"$toString": &next_attempt},
                    "billing_lease_until": {"$add":[server_seconds(),DELIVERY_LEASE_SECONDS]},
                    "billing_last_attempt_at": server_seconds(),
                    "billing_attempts": next_attempt,
                }}],
            )
            .sort(doc! { "billing_retry_at": 1, "ended_at": 1, "_id": 1 })
            .return_document(ReturnDocument::After)
            .await
            .map_err(BillingStorageError::Driver)?;
        row.map(|row| {
            let payload = row
                .get_str("billing_payload")
                .ok()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|error| BillingStorageError::Corrupt(error.to_string()))?;
            Ok(Delivery {
                event: usage_record_codec::read_event(&row, self.version)
                    .map_err(BillingStorageError::Corrupt)?,
                claim: row
                    .get_str("billing_claim")
                    .map_err(|error| BillingStorageError::Corrupt(error.to_string()))?
                    .into(),
                payload,
            })
        })
        .transpose()
    }

    // formal: core — Freeze once on the exact active claim and admit only one matched row. | billing_store_rules::billing_claim_write
    pub async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        payload: &serde_json::Value,
        now: i64,
    ) -> Result<(), BillingStorageError> {
        let mut filter = active_claim(delivery, now, self.version);
        filter.insert("billing_payload", doc! { "$exists": false });
        let updated = self
            .events
            .update_one(
                filter,
                doc! { "$set": { "billing_payload": payload.to_string() } },
            )
            .await
            .map_err(BillingStorageError::Driver)?;
        if !billing_claim_write(updated.matched_count) {
            return Err(BillingStorageError::Conflict);
        }
        Ok(())
    }

    /// A late worker cannot resurrect an expired or replaced delivery claim.
    // formal: core — Dispatch the proved renewal without a sending marker. | billing_store_rules::billing_begin
    pub async fn renew_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), BillingStorageError> {
        self.update_usage_claim(delivery, now, false).await
    }

    // formal: core — Dispatch the proved before-send uncertainty marker. | billing_store_rules::billing_begin
    pub async fn begin_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), BillingStorageError> {
        self.update_usage_claim(delivery, now, true).await
    }

    // formal: core — Use the original lease update and the proved sending marker and write acknowledgement. | billing_store_rules::billing_begin
    async fn update_usage_claim(
        &self,
        delivery: &Delivery,
        now: i64,
        sending: bool,
    ) -> Result<(), BillingStorageError> {
        let mut fields = doc! {"billing_lease_until":{"$max":["$billing_lease_until",
        {"$add":[server_seconds(),DELIVERY_LEASE_SECONDS]}]}};
        if let Some(marker) = billing_begin(sending) {
            // Persist possible acceptance before the network call. A crash can
            // leave an unknown outcome, never an invented successful receipt.
            fields.insert("billing_error", marker);
        }
        let updated = self
            .events
            .update_one(
                active_claim(delivery, now, self.version),
                vec![doc! {"$set":fields}],
            )
            .await
            .map_err(BillingStorageError::Driver)?;
        if !billing_claim_write(updated.matched_count) {
            return Err(BillingStorageError::Conflict);
        }
        Ok(())
    }

    // formal: core — Apply the proved delivered flag and retain uncertain custody until a successful reply. | billing_store_rules::billing_finish
    pub async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
        error: Option<&str>,
    ) -> Result<(), BillingStorageError> {
        let plan = billing_finish(error);
        let mut fields = doc! { "billing_delivered": plan.delivered, "billing_lease_until": 0_i64,
        "billing_retry_at": {"$add":[server_seconds(),300_i64]}, "billing_last_result_at": server_seconds() };
        // A later verification error or duplicate rejection cannot disprove an
        // earlier possible acceptance. Retain custody until a positive receipt.
        let outcome = match plan.error {
            FinishError::RetainOrRecord {
                uncertain,
                received,
            } => doc! {"$cond":[
                {"$eq":["$billing_error",uncertain]},
                uncertain, {"$literal":received},
            ]},
            FinishError::Clear => doc! {"$literal":mongodb::bson::Bson::Null},
        };
        fields.insert("billing_error", outcome);
        let updated = self
            .events
            .update_one(
                active_claim(delivery, now, self.version),
                vec![doc! { "$set": fields }],
            )
            .await
            .map_err(BillingStorageError::Driver)?;
        if !billing_claim_write(updated.matched_count) {
            return Err(BillingStorageError::Conflict);
        }
        Ok(())
    }
}

// formal: blocked — Build the exact MongoDB filter with scalar delivery, version, retry and lease checks. | billing_storage::tests::billing_delivery_predicates_require_scalar_flags
fn pending_claim(now: i64, version: i64, attempts: &Document) -> Document {
    doc! {
        // Keep the indexed predicate and compare the actual BSON value in $expr.
        "billing_delivered": false,
        "billing_retry_at": { "$lte": now }, "billing_lease_until": { "$lte": now },
        "$expr": {"$and":[
            {"$eq":["$billing_delivered", false]},
            current_document_schema(version),
            {"$lte":["$billing_lease_until",server_seconds()]},
            {"$lte":["$billing_retry_at",server_seconds()]},
            {"$in":[{"$type":attempts},["int","long"]]},
            {"$gte":[attempts,0_i64]},
            {"$lt":[attempts,i64::MAX]},
        ]},
    }
}

// formal: blocked — Construct the exact BSON active-claim filter for the MongoDB server clock. | billing_storage::tests::billing_delivery_predicates_require_scalar_flags
fn active_claim(delivery: &Delivery, now: i64, version: i64) -> Document {
    // A claim may survive a rolling upgrade. Confirm its current envelope
    // before changing the lease or persisting any provider delivery state.
    // Query equality can match inside arrays. The expression requires scalar false.
    doc! {
        "_id": delivery.event.transaction_id(), "billing_claim": &delivery.claim,
        "billing_delivered": false, "billing_lease_until": { "$gt": now },
        "$expr": { "$and": [
            { "$eq": ["$billing_delivered", false] },
            current_document_schema(version),
            { "$gt": ["$billing_lease_until", server_seconds()] },
        ] },
    }
}

// formal: blocked — Build MongoDB scalar schema type and version predicates used by the ledger codec. | billing_storage::tests::billing_delivery_predicates_require_scalar_flags
pub fn current_document_schema(version: i64) -> Document {
    // Mongo query equality can match arrays containing the requested version.
    // Match the scalar Int32/Int64 versions accepted by the Rust decoder.
    doc! { "$and": [
        { "$in": [{ "$type": "$document_schema_version" }, ["int", "long"]] },
        { "$eq": ["$document_schema_version", version] },
    ] }
}

// Preserve the indexed caller-time predicates, but never let a skewed or
// rolled-back worker clock claim early or revive an already expired token.
// formal: blocked — MongoDB supplies its clock and performs the original millisecond conversion. | billing_storage::tests::billing_delivery_predicates_require_scalar_flags
fn server_seconds() -> mongodb::bson::Document {
    doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox_usage::{Allocation, UsageEvent, UsageEventKind};
    use cma_types::{SandboxId, SubjectId};
    use mongodb::bson::Bson;

    #[test]
    fn billing_delivery_predicates_require_scalar_flags() {
        let allocation = Allocation {
            running: false,
            cpu_millis: 0,
            memory_mib: 0,
            disk_gib: 0,
        };
        let delivery = Delivery {
            event: UsageEvent {
                sandbox_id: SandboxId("fixture-sandbox".into()),
                owner: SubjectId("fixture-owner".into()),
                revision: 2,
                source_seq: 4,
                kind: UsageEventKind::Checkpoint,
                started_at: 20,
                ended_at: 30,
                quantity: allocation.usage(10).unwrap(),
                next_allocation: allocation.clone(),
                allocation,
                status: "active".into(),
            },
            claim: "7".into(),
            payload: None,
        };
        let attempts = doc! {"$ifNull": ["$billing_attempts", 0_i64]};
        let due = pending_claim(100, 1, &attempts);
        let active = active_claim(&delivery, 100, 1);
        assert_eq!(active.get_str("billing_claim").unwrap(), "7");
        assert_eq!(
            active.get_str("_id").unwrap(),
            delivery.event.transaction_id()
        );
        assert_eq!(
            due.get_document("billing_lease_until").unwrap(),
            &doc! {"$lte":100_i64}
        );
        assert_eq!(
            active.get_document("billing_lease_until").unwrap(),
            &doc! {"$gt":100_i64}
        );
        for filter in [&due, &active] {
            assert!(!filter.get_bool("billing_delivered").unwrap());
            let conditions = filter
                .get_document("$expr")
                .unwrap()
                .get_array("$and")
                .unwrap();
            assert!(conditions.contains(&Bson::Document(doc! {"$eq":["$billing_delivered",false]})));
            assert!(conditions.contains(&Bson::Document(doc! {"$and":[
                {"$in":[{"$type":"$document_schema_version"},["int","long"]]},
                {"$eq":["$document_schema_version",1_i64]},
            ]})));
        }
    }
}
