use super::*;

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
