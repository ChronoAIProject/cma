use super::*;
use mongodb::{bson::DateTime, options::ReturnDocument};

pub(super) async fn server_now(store: &CaptureStore) -> Result<u64, SandboxStoreError> {
    let reply = store
        .database
        .run_command(doc! {"hello":1})
        .await
        .map_err(unavailable)?;
    u64::try_from(
        reply
            .get_datetime("localTime")
            .map_err(unavailable)?
            .timestamp_millis()
            / 1000,
    )
    .map_err(unavailable)
}

impl MeasuredLease {
    pub(super) fn filter(&self) -> Document {
        let mut predicates = lease_shape().to_vec();
        predicates.push(doc! {"$gt":["$lease_until","$$NOW"]});
        doc! {
            "_id":keys::id(&self.stream.key()),
            "lease_holder":&self.holder,
            "lease_generation":self.generation,
            "$expr":{"$and":predicates},
        }
    }
}

fn lease_shape() -> [Document; 3] {
    // Aggregation checks scalar BSON types before the clock comparison grants authority.
    [
        doc! {"$eq":[{"$type":"$lease_holder"},"string"]},
        doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]},
        doc! {"$eq":[{"$type":"$lease_until"},"date"]},
    ]
}

impl CaptureStore {
    pub(crate) async fn claim_measured(
        &self,
        key: &str,
    ) -> Result<Option<MeasuredLease>, SandboxStoreError> {
        if !key.starts_with(&keys::prefix("stream", &self.config.namespace)) {
            return Err(corrupt());
        }
        // The serving member identifies the worker. The counter fences each
        // claim, including a new claim by the same member after expiry.
        let next = doc! {"$add":["$lease_generation",1_i64]};
        let holder = match self.measured_member.as_deref() {
            Some(member) => doc! {"$literal":member},
            // Offline repair and retained single-member assembly use the
            // claim generation as their holder identity.
            None => doc! {"$toString":&next},
        };
        let mut predicates = lease_shape().to_vec();
        predicates.push(doc! {"$lte":["$lease_until","$$NOW"]});
        let row = self
            .collection(INVENTORY)
            .find_one_and_update(
                doc! {"_id":keys::id(key),"lease_generation":{"$gte":0_i64,"$lt":i64::MAX},
                "$expr":{"$and":predicates}},
                vec![doc! {"$set":{"lease_holder":holder,"lease_generation":next,
                "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",120_000_i64]}}}],
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        row.map(|row| {
            Ok(MeasuredLease {
                stream: MeasuredStream::read(&row).map_err(format_error)?,
                holder: row.get_str("lease_holder").map_err(unavailable)?.into(),
                generation: row.get_i64("lease_generation").map_err(unavailable)?,
                now: u64::try_from(
                    row.get_datetime("lease_started_at")
                        .map_err(unavailable)?
                        .timestamp_millis()
                        / 1000,
                )
                .map_err(unavailable)?,
            })
        })
        .transpose()
    }

    pub(crate) async fn release_measured(
        &self,
        lease: &MeasuredLease,
    ) -> Result<(), SandboxStoreError> {
        self.collection(INVENTORY)
            .update_one(
                lease.filter(),
                doc! {"$set":{"lease_until":DateTime::from_millis(0)}},
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn fence_measured(
        &self,
        session: &mut ClientSession,
        lease: &MeasuredLease,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let mut filter = lease.filter();
        filter.insert("record", encode(&lease.stream).map_err(Domain)?);
        let changed = self
            .collection(INVENTORY)
            .update_one(filter, doc! {"$inc":{"publication_fence":1_i64}})
            .session(session)
            .await
            .map_err(Driver)?;
        if changed.matched_count != 1 {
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
