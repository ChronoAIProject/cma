//! Connect the Usage billing store to the original application collection.
use super::{Document, MongoSandboxStore, SandboxStoreError, DOCUMENT_SCHEMA_VERSION};
pub(crate) use cma_usage::billing_exporter::Delivery;
use cma_usage::billing_storage::{self, BillingDeliveryStore, BillingStorageError};

impl MongoSandboxStore {
    // formal: blocked — Borrow the existing MongoDB usage collection for the proved billing write operations. | usage_delivery_holds_malformed_delivered_flags
    fn billing_storage(&self) -> BillingDeliveryStore<'_> {
        BillingDeliveryStore::new(&self.sandbox_usage_events, DOCUMENT_SCHEMA_VERSION)
    }

    // formal: blocked — Execute the existing MongoDB claim and translate only its returned error. | usage_delivery_holds_malformed_delivered_flags
    pub(crate) async fn claim_usage_delivery(
        &self,
        now: i64,
    ) -> Result<Option<Delivery>, SandboxStoreError> {
        self.billing_storage()
            .claim_usage_delivery(now)
            .await
            .map_err(storage_error)
    }

    // formal: blocked — Run the MongoDB freeze using the verified single-row acknowledgement. | usage_delivery_holds_malformed_delivered_flags
    pub(crate) async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        payload: &serde_json::Value,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        self.billing_storage()
            .freeze_usage_delivery(delivery, payload, now)
            .await
            .map_err(storage_error)
    }

    // formal: blocked — Renew the MongoDB lease through the verified renewal plan. | usage_delivery_holds_malformed_delivered_flags
    pub(crate) async fn renew_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        self.billing_storage()
            .renew_usage_delivery(delivery, now)
            .await
            .map_err(storage_error)
    }

    // formal: blocked — Begin the MongoDB delivery through the verified uncertainty marker. | usage_delivery_holds_malformed_delivered_flags
    pub(crate) async fn begin_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
    ) -> Result<(), SandboxStoreError> {
        self.billing_storage()
            .begin_usage_delivery(delivery, now)
            .await
            .map_err(storage_error)
    }

    // formal: blocked — Finish the MongoDB delivery through the verified custody plan. | usage_delivery_holds_malformed_delivered_flags
    pub(crate) async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
        error: Option<&str>,
    ) -> Result<(), SandboxStoreError> {
        self.billing_storage()
            .finish_usage_delivery(delivery, now, error)
            .await
            .map_err(storage_error)
    }
}

// formal: blocked — BSON constructs the original scalar schema predicate for the usage reader. | usage_delivery_preserves_unsupported_rows_and_serves_a_due_sibling
pub(super) fn current_document_schema() -> Document {
    billing_storage::current_document_schema(DOCUMENT_SCHEMA_VERSION)
}

// formal: blocked — Convert the MongoDB error payload or carry the exact corruption and conflict variants. | usage_delivery_preserves_unsupported_rows_and_serves_a_due_sibling
fn storage_error(error: BillingStorageError) -> SandboxStoreError {
    match error {
        BillingStorageError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
        BillingStorageError::Corrupt(error) => SandboxStoreError::Corrupt(error),
        BillingStorageError::Conflict => SandboxStoreError::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{event_document, UsageEvent};
    use super::*;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::{
        sandbox_usage::{Allocation, UsageEventKind},
        SandboxId, SubjectId,
    };
    use mongodb::bson::{doc, Bson, RawDocumentBuf};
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

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn usage_delivery_holds_malformed_delivered_flags() {
        let (client, name) = fixtures::database("usage_delivery_flag").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let events = &store.sandbox_usage_events;
        let malformed_flags = [
            Bson::Array(vec![Bson::Boolean(false)]),
            Bson::Array(vec![Bson::Boolean(true), Bson::Boolean(false)]),
        ];
        let mut malformed = Vec::new();
        for (index, value) in malformed_flags.iter().enumerate() {
            let event = event(&format!("malformed-{index}"), 20);
            let id = event.transaction_id();
            let mut row = event_document(&event).unwrap();
            row.insert("billing_delivered", value.clone());
            events.insert_one(row).await.unwrap();
            malformed.push((id.clone(), raw_row(events, &id).await));
        }

        let supported = event("supported", 30);
        let id = supported.transaction_id();
        events
            .insert_one(event_document(&supported).unwrap())
            .await
            .unwrap();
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
        for (id, before) in malformed {
            assert_eq!(raw_row(events, &id).await.as_bytes(), before.as_bytes());
        }

        let payload = serde_json::json!({ "fixture": true });
        for value in malformed_flags {
            events
                .update_one(
                    doc! { "_id": &id },
                    doc! { "$set": { "billing_delivered": value } },
                )
                .await
                .unwrap();
            let before = raw_row(events, &id).await;
            for result in [
                store.freeze_usage_delivery(&delivery, &payload, now).await,
                store.renew_usage_delivery(&delivery, now).await,
                store.begin_usage_delivery(&delivery, now).await,
                store.finish_usage_delivery(&delivery, now, None).await,
            ] {
                assert!(matches!(result, Err(SandboxStoreError::Conflict)));
            }
            assert_eq!(raw_row(events, &id).await.as_bytes(), before.as_bytes());
        }
        client.database(&name).drop().await.unwrap();
    }
}
