use super::*;
use crate::store::sandbox_events::TransactionEventError;
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Producer {
    #[serde(rename = "_id")]
    id: Identity,
    document_schema_version: i64,
    destination: String,
    forbidden: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    usage_transport_namespace: String,
}

impl CaptureStore {
    // Document IDs cannot collide with C1's string namespace inventory IDs.
    // Existing inventory custody and schema preflight apply; no startup DDL.
    pub(super) async fn bind_producer(&self, destination: &str) -> Result<bool, SandboxStoreError> {
        if destination.len() != 64
            || !destination
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(corrupt());
        }
        let id = doc! {"usage_transport_namespace": &self.config.namespace};
        let rows = self.collection(INVENTORY);
        if rows
            .find_one(doc! {"_id":&id})
            .await
            .map_err(unavailable)?
            .is_none()
        {
            let row = mongodb::bson::serialize_to_document(&Producer {
                id: Identity {
                    usage_transport_namespace: self.config.namespace.clone(),
                },
                document_schema_version: 1,
                destination: destination.into(),
                forbidden: false,
            })
            .map_err(|_| corrupt())?;
            if let Err(error) = rows.insert_one(row).await {
                if !super::super::sandbox_mongo::is_duplicate_key(&error) {
                    return Err(unavailable(error));
                }
            }
        }
        let row = rows
            .find_one(doc! {"_id":id})
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let producer: Producer =
            mongodb::bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        if producer.document_schema_version != 1 || producer.destination != destination {
            return Err(corrupt());
        }
        Ok(producer.forbidden)
    }

    pub(super) async fn forbid_producer(
        &self,
        destination: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionEventError> {
        let identity = doc! {
            "_id":{"usage_transport_namespace":&self.config.namespace},
            "document_schema_version":1_i64,
            "destination":destination,
            "$expr":{"$and":[
                {"$eq":[{"$type":"$_id"},"object"]},
                {"$eq":[{"$type":"$_id.usage_transport_namespace"},"string"]},
                {"$in":[{"$type":"$document_schema_version"},["int","long"]]},
                {"$eq":[{"$type":"$destination"},"string"]},
            ]},
        };
        let result = self
            .collection(INVENTORY)
            .update_one(identity, doc! {"$set":{"forbidden":true}})
            .session(session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if result.matched_count != 1 {
            return Err(TransactionEventError::Domain(corrupt()));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) async fn exercise_malformed_forbidden(capture: &CaptureStore, claim: &DeliveryAttempt) {
    use mongodb::bson::{Bson, Timestamp};

    let events = capture.collection(OUTBOX);
    let event_filter = doc! {"_id": &claim.event.event_id};
    let event = events
        .find_one(event_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let producers = capture.collection(INVENTORY);
    let producer_filter = doc! {"_id":{"usage_transport_namespace":capture.namespace()}};
    let producer = producers
        .find_one(producer_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let array = |value| Bson::Array(vec![value]);
    for (field, value) in [
        ("digest", array(claim.event.digest.clone().into())),
        ("delivery.version", array(Bson::Int32(1))),
        ("delivery.version", Bson::Double(1.0)),
        (
            "delivery.destination",
            array(claim.destination.clone().into()),
        ),
        (
            "delivery.attempt_id",
            array(claim.attempt_id.clone().into()),
        ),
        ("delivery.generation", array(Bson::Int64(claim.generation))),
        ("delivery.generation", Bson::Double(claim.generation as f64)),
        ("delivery.status", array("pending".into())),
        (
            "delivery.lease_until",
            Bson::Timestamp(Timestamp {
                time: 0,
                increment: 0,
            }),
        ),
    ] {
        let fields = Document::from_iter([(field.to_owned(), value)]);
        events
            .update_one(event_filter.clone(), doc! {"$set":fields})
            .await
            .unwrap();
        let malformed = events.find_one(event_filter.clone()).await.unwrap();
        assert!(
            !capture
                .finish_delivery(claim, DeliveryOutcome::ProducerForbidden)
                .await
                .unwrap(),
            "{field}"
        );
        assert_eq!(
            events.find_one(event_filter.clone()).await.unwrap(),
            malformed,
            "{field}"
        );
        assert_eq!(
            producers
                .find_one(producer_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&producer),
            "{field}"
        );
        events
            .replace_one(event_filter.clone(), event.clone())
            .await
            .unwrap();
    }

    for (field, value) in [
        ("destination", array(claim.destination.clone().into())),
        ("document_schema_version", array(Bson::Int64(1))),
        ("document_schema_version", Bson::Double(1.0)),
        (
            "_id",
            Bson::Document(doc! {"usage_transport_namespace":[capture.namespace()]}),
        ),
    ] {
        let mut malformed = producer.clone();
        malformed.insert(field, value);
        let malformed_filter = doc! {"_id":malformed.get("_id").unwrap().clone()};
        producers.delete_one(producer_filter.clone()).await.unwrap();
        producers.insert_one(malformed.clone()).await.unwrap();
        assert!(
            matches!(
                capture
                    .finish_delivery(claim, DeliveryOutcome::ProducerForbidden)
                    .await,
                Err(SandboxStoreError::Corrupt(_))
            ),
            "{field}"
        );
        assert_eq!(
            events
                .find_one(event_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&event),
            "{field}"
        );
        assert_eq!(
            producers.find_one(malformed_filter.clone()).await.unwrap(),
            Some(malformed),
            "{field}"
        );
        producers.delete_one(malformed_filter).await.unwrap();
        producers.insert_one(producer.clone()).await.unwrap();
    }

    // Exercise the other supported BSON integer widths on the live claim.
    events
        .update_one(
            event_filter,
            doc! {"$set":{
                "delivery.version":1_i64,
                "delivery.generation":i32::try_from(claim.generation).unwrap(),
            }},
        )
        .await
        .unwrap();
    producers
        .update_one(
            producer_filter,
            doc! {"$set":{"document_schema_version":1_i32}},
        )
        .await
        .unwrap();
    assert!(capture
        .finish_delivery(claim, DeliveryOutcome::ProducerForbidden)
        .await
        .unwrap());
    assert!(capture.producer_blocked(&claim.destination).await.unwrap());
}
