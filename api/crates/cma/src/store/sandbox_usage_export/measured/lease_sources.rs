use super::*;
use cma_usage::measured_lease_storage::{self, MeasuredClaimError, MeasuredFenceError};
#[cfg(test)]
use mongodb::bson::DateTime;

// formal: core — Read the database's actual server time. | measured_lease_rules::measured_lease_seconds
pub(super) async fn server_now(store: &CaptureStore) -> Result<u64, SandboxStoreError> {
    measured_lease_storage::server_now(&store.database)
        .await
        .ok_or_else(|| unavailable("measured server time unavailable"))
}

// formal: core — Use the per-holder active filter with the verified strict expiry. | measured_lease_rules::measured_lease_clock
pub(super) fn filter(lease: &MeasuredLease) -> Document {
    measured_lease_storage::active_filter(lease)
}

impl CaptureStore {
    // formal: core — Pass the original measured inventory, scope and configured holder. | measured_lease_rules::measured_lease_scope | measured_lease_rules::measured_claim_plan
    pub(crate) async fn claim_measured(&self, key: &str) -> Result<Option<MeasuredLease>, SandboxStoreError> {
        measured_lease_storage::claim_measured(
            &self.collection(INVENTORY),
            &self.config.namespace,
            key,
            self.measured_member.as_deref(),
        )
        .await
        .map_err(|error| match error {
            MeasuredClaimError::Unavailable => unavailable("measured lease unavailable"),
            MeasuredClaimError::Corrupt => corrupt(),
            MeasuredClaimError::Record(error) => record_error(error),
        })
    }

    // formal: core — Release only the original measured holder and generation. | measured_lease_rules::measured_lease_clock
    pub(crate) async fn release_measured(&self, lease: &MeasuredLease) -> Result<(), SandboxStoreError> {
        measured_lease_storage::release_measured(&self.collection(INVENTORY), lease)
            .await
            .map_err(unavailable)
    }

    // formal: core — Preserve the caller transaction and distinguish the retryable driver result. | measured_lease_rules::measured_lease_fenced
    pub(super) async fn fence_measured(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let record = encode(&lease.stream).map_err(Domain)?;
        measured_lease_storage::fence_measured(&self.collection(INVENTORY), session, lease, record)
            .await
            .map_err(|error| match error {
                MeasuredFenceError::Driver(error) => Driver(error),
                MeasuredFenceError::Conflict => Domain(SandboxStoreError::Conflict),
            })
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
        use mongodb::bson::{Bson, Timestamp};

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
