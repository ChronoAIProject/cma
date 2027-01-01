//! Durable delivery claims and immutable provider requests on usage intervals.
use super::*;
use mongodb::options::ReturnDocument;

pub(crate) use cma_usage::billing_lease::DELIVERY_LEASE_SECONDS;

pub(crate) struct Delivery {
    pub event: UsageEvent,
    pub claim: String,
    pub payload: Option<serde_json::Value>,
}

impl MongoSandboxStore {
    pub(crate) async fn claim_usage_delivery(
        &self,
        now: i64,
    ) -> Result<Option<Delivery>, SandboxStoreError> {
        let attempts = doc! {"$ifNull":["$billing_attempts", 0_i64]};
        let next_attempt = doc! {"$add":[&attempts, 1_i64]};
        let row = self
            .sandbox_usage_events
            .find_one_and_update(
                doc! {
                    "billing_delivered": false,
                    "billing_retry_at": { "$lte": now }, "billing_lease_until": { "$lte": now },
                    "$expr": {"$and":[
                        current_document_schema(),
                        {"$lte":["$billing_lease_until",server_seconds()]},
                        {"$lte":["$billing_retry_at",server_seconds()]},
                        {"$in":[{"$type":&attempts},["int","long"]]},
                        {"$gte":[&attempts,0_i64]},
                        {"$lt":[&attempts,i64::MAX]},
                    ]},
                },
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
            .map_err(unavailable)?;
        row.map(|row| {
            let payload = row
                .get_str("billing_payload")
                .ok()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(Delivery {
                event: read_event(&row)?,
                claim: row
                    .get_str("billing_claim")
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    .into(),
                payload,
            })
        })
        .transpose()
    }

    pub(crate) async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        payload: &serde_json::Value,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        let mut filter = active_claim(delivery, now);
        filter.insert("billing_payload", doc! { "$exists": false });
        let updated = self
            .sandbox_usage_events
            .update_one(
                filter,
                doc! { "$set": { "billing_payload": payload.to_string() } },
            )
            .await
            .map_err(unavailable)?;
        if updated.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    /// A late worker cannot resurrect an expired or replaced delivery claim.
    pub(crate) async fn renew_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        self.update_usage_claim(delivery, now, false).await
    }

    pub(crate) async fn begin_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        self.update_usage_claim(delivery, now, true).await
    }

    async fn update_usage_claim(
        &self,
        delivery: &Delivery,
        now: i64,
        sending: bool,
    ) -> Result<(), SandboxStoreError> {
        let mut fields = doc! {"billing_lease_until":{"$max":["$billing_lease_until",
        {"$add":[server_seconds(),DELIVERY_LEASE_SECONDS]}]}};
        if sending {
            // Persist possible acceptance before the network call. A crash can
            // leave an unknown outcome, never an invented successful receipt.
            fields.insert("billing_error", "provider_outcome_unknown");
        }
        let updated = self
            .sandbox_usage_events
            .update_one(active_claim(delivery, now), vec![doc! {"$set":fields}])
            .await
            .map_err(unavailable)?;
        if updated.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    pub(crate) async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
        error: Option<&str>,
    ) -> Result<(), SandboxStoreError> {
        let mut fields = doc! { "billing_delivered": error.is_none(), "billing_lease_until": 0_i64,
        "billing_retry_at": {"$add":[server_seconds(),300_i64]}, "billing_last_result_at": server_seconds() };
        // A later verification error or duplicate rejection cannot disprove an
        // earlier possible acceptance. Retain custody until a positive receipt.
        let outcome = match error {
            Some(error) => doc! {"$cond":[
                {"$eq":["$billing_error","provider_outcome_unknown"]},
                "provider_outcome_unknown", {"$literal":error},
            ]},
            None => doc! {"$literal":mongodb::bson::Bson::Null},
        };
        fields.insert("billing_error", outcome);
        let updated = self
            .sandbox_usage_events
            .update_one(active_claim(delivery, now), vec![doc! { "$set": fields }])
            .await
            .map_err(unavailable)?;
        if updated.matched_count != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

fn active_claim(delivery: &Delivery, now: i64) -> Document {
    // A claim may survive a rolling upgrade. Confirm its current envelope
    // before changing the lease or persisting any provider delivery state.
    doc! {
        "_id": delivery.event.transaction_id(), "billing_claim": &delivery.claim,
        "billing_delivered": false, "billing_lease_until": { "$gt": now },
        "$expr": { "$and": [
            current_document_schema(),
            { "$gt": ["$billing_lease_until", server_seconds()] },
        ] },
    }
}

pub(super) fn current_document_schema() -> Document {
    // Mongo query equality can match arrays containing the requested version.
    // Match the scalar Int32/Int64 versions accepted by the Rust decoder.
    doc! { "$and": [
        { "$in": [{ "$type": "$document_schema_version" }, ["int", "long"]] },
        { "$eq": ["$document_schema_version", DOCUMENT_SCHEMA_VERSION] },
    ] }
}

// Preserve the indexed caller-time predicates, but never let a skewed or
// rolled-back worker clock claim early or revive an already expired token.
fn server_seconds() -> mongodb::bson::Document {
    doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}}
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::{
        sandbox_usage::{Allocation, UsageEventKind},
        SandboxId, SubjectId,
    };
    use mongodb::bson::{Bson, RawDocumentBuf};
    use mongodb::Collection;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn event(id: &str, ended_at: u64) -> UsageEvent {
        let allocation = Allocation {
            running: true,
            cpu_millis: 1000,
            memory_mib: 1024,
            disk_gib: 1,
        };
        UsageEvent {
            sandbox_id: SandboxId(id.into()),
            owner: SubjectId("usage-owner".into()),
            revision: 2,
            source_seq: 2,
            kind: UsageEventKind::Checkpoint,
            started_at: ended_at - 10,
            ended_at,
            quantity: allocation.usage(10).unwrap(),
            next_allocation: allocation.clone(),
            allocation,
            status: "active".into(),
        }
    }

    async fn raw_row(events: &Collection<Document>, id: &str) -> RawDocumentBuf {
        events
            .clone_with_type::<RawDocumentBuf>()
            .find_one(doc! { "_id": id })
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn usage_delivery_preserves_unsupported_rows_and_serves_a_due_sibling() {
        let (client, name) = fixtures::database("usage_claim").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let events = &store.sandbox_usage_events;
        let mut unsupported = Vec::new();
        for (id, version) in [
            ("future", Some(Bson::Int64(2))),
            ("array", Some(Bson::Array(vec![Bson::Int64(1)]))),
            ("float", Some(Bson::Double(1.0))),
            ("missing", None),
        ] {
            let event = event(id, 20);
            let id = event.transaction_id();
            let mut document = event_document(&event).unwrap();
            match version {
                Some(version) => {
                    document.insert("document_schema_version", version);
                }
                None => {
                    document.remove("document_schema_version");
                }
            }
            events.insert_one(document).await.unwrap();
            unsupported.push((id.clone(), raw_row(events, &id).await));
        }

        let supported = event("supported", 30);
        let mut document = event_document(&supported).unwrap();
        document.insert("document_schema_version", 1_i32);
        events.insert_one(document).await.unwrap();
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        let delivery = store.claim_usage_delivery(now).await.unwrap().unwrap();
        assert_eq!(delivery.event, supported);
        assert!(store.claim_usage_delivery(now).await.unwrap().is_none());
        for (id, before) in &unsupported {
            assert_eq!(raw_row(events, id).await.as_bytes(), before.as_bytes());
        }

        let id = supported.transaction_id();
        events
            .update_one(
                doc! { "_id": &id },
                doc! { "$set": { "document_schema_version": 2_i64 } },
            )
            .await
            .unwrap();
        let before = raw_row(events, &id).await;
        let payload = serde_json::json!({ "fixture": true });
        for result in [
            store.freeze_usage_delivery(&delivery, &payload, now).await,
            store.renew_usage_delivery(&delivery, now).await,
            store.begin_usage_delivery(&delivery, now).await,
            store.finish_usage_delivery(&delivery, now, None).await,
        ] {
            assert!(matches!(result, Err(SandboxStoreError::Conflict)));
        }
        assert_eq!(raw_row(events, &id).await.as_bytes(), before.as_bytes());
        client.database(&name).drop().await.unwrap();
    }
}
