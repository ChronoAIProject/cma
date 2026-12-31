use super::*;

pub(in crate::store::sandbox_usage_export) async fn exercise_expired_forbidden(
    capture: &CaptureStore,
    stream: &str,
) {
    let destination = "a".repeat(64);
    let claim = capture
        .claim_delivery(stream, &destination)
        .await
        .unwrap()
        .unwrap();
    let rows = capture.collection(OUTBOX);
    let event = doc! {"_id": &claim.event.event_id};
    let expired = DateTime::from_millis(0);
    rows.update_one(
        event.clone(),
        doc! {"$set": {"delivery.lease_until": expired, "delivery.due_at": expired}},
    )
    .await
    .unwrap();
    let successor = capture
        .claim_delivery(stream, &destination)
        .await
        .unwrap()
        .unwrap();
    assert!(successor.generation > claim.generation);
    let before = rows.find_one(event.clone()).await.unwrap().unwrap();
    let producers = capture.collection(INVENTORY);
    let producer = doc! {"_id": {"usage_transport_namespace": capture.namespace()}};
    let producer_before = producers.find_one(producer.clone()).await.unwrap().unwrap();

    assert!(!capture
        .finish_delivery(&claim, DeliveryOutcome::ProducerForbidden)
        .await
        .unwrap());
    assert_eq!(rows.find_one(event).await.unwrap().unwrap(), before);
    assert_eq!(
        producers.find_one(producer).await.unwrap().unwrap(),
        producer_before
    );
    assert!(!capture.producer_blocked(&destination).await.unwrap());
    super::super::producer_fixtures::exercise_malformed_forbidden(capture, &successor).await;
}
