use super::*;
use cma_usage::usage_export::measured::lease::{
    active_filter, claim_write, fence_write, measured_lease_fenced, measured_lease_scope,
    measured_lease_seconds, release_write,
};
use mongodb::options::ReturnDocument;

// formal: blocked — MongoDB run_command and BSON datetime access supply the clock. measured_lease_seconds proves conversion. | measured_usage::measured_lease_preserves_exact_claim_and_fence
pub(super) async fn server_now(store: &CaptureStore) -> Result<u64, SandboxStoreError> {
    let reply = store
        .database
        .run_command(doc! {"hello":1})
        .await
        .map_err(unavailable)?;
    let millis = reply.get_datetime("localTime").map_err(unavailable)?;
    measured_lease_seconds(millis.timestamp_millis()).ok_or_else(|| unavailable("server clock"))
}

impl MeasuredLease {
    // formal: core — BSON active_filter binds the exact stream, holder, generation and measured_lease_clock deadline. | measured_usage::measured_lease_preserves_exact_claim_and_fence
    pub(super) fn filter(&self) -> Document {
        active_filter(&self.stream, &self.holder, self.generation)
    }
}

impl CaptureStore {
    // formal: blocked — MongoDB find_one_and_update atomically applies the BSON plan and returns the record. measured_lease_scope, measured_claim_plan, measured_lease_clock and measured_lease_seconds prove the inputs and conversion. | measured_usage::measured_lease_preserves_exact_claim_and_fence
    pub(crate) async fn claim_measured(
        &self,
        key: &str,
    ) -> Result<Option<MeasuredLease>, SandboxStoreError> {
        if !measured_lease_scope(key, &keys::prefix("stream", &self.config.namespace)) {
            return Err(corrupt());
        }
        let (filter, update) = claim_write(key, self.measured_member.as_deref());
        let row = self
            .collection(INVENTORY)
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        row.map(|row| {
            Ok(MeasuredLease {
                stream: MeasuredStream::read(&row).map_err(format_error)?,
                holder: row.get_str("lease_holder").map_err(unavailable)?.into(),
                generation: row.get_i64("lease_generation").map_err(unavailable)?,
                now: measured_lease_seconds(
                    row.get_datetime("lease_started_at")
                        .map_err(unavailable)?
                        .timestamp_millis(),
                )
                .ok_or_else(|| unavailable("lease clock"))?,
            })
        })
        .transpose()
    }

    // formal: blocked — MongoDB applies release_write under the exact active_filter from measured_lease_clock. | measured_usage::measured_lease_preserves_exact_claim_and_fence
    pub(crate) async fn release_measured(
        &self,
        lease: &MeasuredLease,
    ) -> Result<(), SandboxStoreError> {
        self.collection(INVENTORY)
            .update_one(lease.filter(), release_write())
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    // formal: blocked — The MongoDB session applies the fenced write. measured_lease_fenced checks its matched count. | measured_usage::measured_lease_preserves_exact_claim_and_fence
    pub(super) async fn fence_measured(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let (filter, update) = fence_write(&lease.stream, &lease.holder, lease.generation)
            .map_err(format_error)
            .map_err(Domain)?;
        let changed = self
            .collection(INVENTORY)
            .update_one(filter, update)
            .session(session)
            .await
            .map_err(Driver)?;
        if !measured_lease_fenced(changed.matched_count) {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}

#[cfg(test)]
impl CaptureStore {
    pub(in crate::store::sandbox_usage_export) async fn exercise_malformed_measured_lease(
        &self,
        key: &str,
        lease: &MeasuredLease,
    ) {
        use crate::store::usage_reports::CONTROL;
        use futures_util::TryStreamExt as _;
        use layer2_core::sandbox_usage_evidence::ExpectedMinute;
        use mongodb::bson::{Bson, DateTime, Timestamp};

        let inventory = self.collection(INVENTORY);
        let filter = doc! {"_id": keys::id(key)};
        let original = inventory.find_one(filter.clone()).await.unwrap().unwrap();
        let expires = *original.get_datetime("lease_until").unwrap();
        let control = self.collection(CONTROL);
        let observer = doc! {
            "_id":"observer","document_schema_version":1_i64,"revision":1_i64,"control_write_fence":0_i64
        };
        let observer_id = doc! {"_id":"observer"};
        control
            .replace_one(observer_id.clone(), observer.clone())
            .upsert(true)
            .await
            .unwrap();
        let minute = lease.stream.next_minute;
        let publication = MeasuredInput {
            stream: lease.stream.clone(),
            minute,
            replay: false,
            mapping_revision: 1,
            captures: vec![],
            bindings: vec![],
            bridges: vec![],
            expected: ExpectedMinute {
                sandbox_id: lease.stream.sandbox_id.clone(),
                owner: lease.stream.owner.clone(),
                bucket_start: minute,
                compute: vec![],
                home: vec![],
            },
            resource: ResourceSnapshot {
                runtime_id: None,
                runtime_generation: None,
                home_id: None,
                home_generation: None,
            },
            hold: Some("fixture_hold".into()),
            predecessor: None,
            previous_evidence: None,
        }
        .freeze(vec![], true)
        .unwrap();
        let inventory_rows = || async {
            inventory
                .find(doc! {})
                .sort(doc! {"_id":1})
                .await
                .unwrap()
                .try_collect::<Vec<_>>()
                .await
                .unwrap()
        };
        for malformed in [
            doc! {"lease_until":Bson::Null},
            doc! {"lease_until":0_i64},
            doc! {"lease_until":Timestamp {time: 0, increment: 0}},
            doc! {"lease_holder":[&lease.holder]},
            doc! {"lease_generation":[lease.generation]},
            doc! {"lease_holder":[&lease.holder],"lease_until":DateTime::from_millis(0)},
            doc! {"lease_generation":[lease.generation],"lease_until":DateTime::from_millis(0)},
        ] {
            let mut fields = doc! {
                "lease_until":expires,"lease_holder":&lease.holder,"lease_generation":lease.generation
            };
            fields.extend(malformed);
            inventory
                .update_one(filter.clone(), doc! {"$set":fields})
                .await
                .unwrap();
            let before = inventory_rows().await;
            assert!(self.claim_measured(key).await.unwrap().is_none());
            assert!(matches!(
                self.publish_measured(lease, &publication).await,
                Err(SandboxStoreError::Conflict)
            ));
            self.release_measured(lease).await.unwrap();
            assert_eq!(inventory_rows().await, before);
            assert_eq!(
                control
                    .find_one(observer_id.clone())
                    .await
                    .unwrap()
                    .unwrap(),
                observer
            );
            for collection in [OUTBOX, EVIDENCE] {
                assert_eq!(
                    self.collection(collection)
                        .count_documents(doc! {})
                        .await
                        .unwrap(),
                    0
                );
            }
        }
        inventory
            .replace_one(filter.clone(), original)
            .await
            .unwrap();
        assert!(!self.publish_measured(lease, &publication).await.unwrap());
        let published = inventory.find_one(filter).await.unwrap().unwrap();
        assert_eq!(published.get_i64("publication_fence").unwrap(), 1);
        assert_eq!(
            self.collection(EVIDENCE)
                .count_documents(doc! {})
                .await
                .unwrap(),
            1
        );
    }
}
