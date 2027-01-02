use super::*;
use crate::{
    producer_token::{oauth::ClientCredentialsProvider, ProducerScope},
    producer_token_fixture::{issued, Server},
    sandbox_usage_export::http_for_test,
};
use mongodb::bson::DateTime;

async fn expire_claim(f: &Fixture, stream: &str) {
    let expired = DateTime::from_millis(0);
    let result =
        f.db.collection::<Document>(OUTBOX)
            .update_one(
                doc! {"stream_id": stream, "sequence": 1_i64},
                doc! {"$set": {"delivery.lease_until": expired, "delivery.due_at": expired}},
            )
            .await
            .unwrap();
    assert_eq!(result.matched_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_opening_replays_once_across_replicas_and_recovers_a_lost_reply() {
    let f = Fixture::new(true).await;
    let stream = delivery::stream(&f, "held-opening").await;
    let destination = "a".repeat(64);
    let capture = f.capture();
    let first = capture
        .claim_delivery(&stream, &destination)
        .await
        .unwrap()
        .unwrap();
    assert!(capture
        .finish_delivery(&first, DeliveryOutcome::Hold("invalid_contract"))
        .await
        .unwrap());
    let inbox = Inbox::new(&f, true);
    let worker = UsageExporter::for_test(capture, destination.clone(), inbox.clone());
    worker.sweep(&mut Default::default()).await.unwrap();
    assert!(inbox.submissions.lock().unwrap().is_empty());

    expire_claim(&f, &stream).await;
    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let reopened = CaptureStore::open(&peer, f.db.name(), config())
        .await
        .unwrap();
    let other = UsageExporter::for_test(reopened.clone(), destination.clone(), inbox.clone());
    let mut left = crate::sandbox_usage_export::EventSweepCursor::default();
    let mut right = crate::sandbox_usage_export::EventSweepCursor::default();
    let (a, b) = tokio::join!(worker.sweep(&mut left), other.sweep(&mut right));
    a.unwrap();
    b.unwrap();
    assert_eq!(
        *inbox.submissions.lock().unwrap(),
        vec![(first.event.event_id.clone(), first.event.payload.clone())]
    );
    assert!(!reopened
        .finish_delivery(&first, DeliveryOutcome::Hold("invalid_contract"))
        .await
        .unwrap());
    expire_claim(&f, &stream).await;
    let recovered = Inbox::new(&f, false);
    UsageExporter::for_test(reopened.clone(), destination.clone(), recovered.clone())
        .sweep_one(&mut Default::default())
        .await
        .unwrap();
    assert!(recovered.submissions.lock().unwrap().is_empty());
    let next = reopened
        .claim_delivery(&stream, &destination)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.event.sequence, 2);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn array_rejection_holds_the_opening_without_replay() {
    let f = Fixture::new(true).await;
    let stream = delivery::stream(&f, "malformed-opening-rejection").await;
    let server = Server::new(vec![
        issued("fixture", 3600),
        (404, String::new()),
        (404, String::new()),
        (400, r#"["produced_at_in_future"]"#.into()),
    ])
    .await;
    let tokens = ClientCredentialsProvider::new(
        &server.url,
        "fixture-client".into(),
        "fixture-secret".into(),
        ProducerScope::Usage,
    )
    .unwrap();
    let transport = http_for_test(server.url.clone(), tokens);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), transport);
    worker.sweep(&mut Default::default()).await.unwrap();
    expire_claim(&f, &stream).await;
    worker.sweep(&mut Default::default()).await.unwrap();
    let row = f
        .db
        .collection::<Document>(OUTBOX)
        .find_one(doc! {"stream_id": &stream, "sequence": 1_i64})
        .await
        .unwrap()
        .unwrap();
    let delivery = row.get_document("delivery").unwrap();
    assert_eq!(delivery.get_str("status").unwrap(), "held");
    assert_eq!(delivery.get_str("reason").unwrap(), "invalid_response");
    assert_eq!(delivery.get_i64("generation").unwrap(), 1);
    assert_eq!(server.calls.lock().unwrap().len(), 4);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn refused_opening_stops_after_three_resends_and_an_uncertain_last_post_only_reads() {
    for (last, transient_read) in [(400, false), (503, false), (503, true)] {
        let f = Fixture::new(true).await;
        let stream = delivery::stream(&f, "refused-opening").await;
        let rows = f.db.collection::<Document>(OUTBOX);
        let key = doc! {"stream_id": &stream, "sequence": 1_i64};
        let original = rows.find_one(key.clone()).await.unwrap().unwrap();
        let mut replies = vec![issued("fixture", 3600)];
        for status in [400, 400, 400, last] {
            replies.push((404, String::new()));
            replies.push((404, String::new()));
            replies.push((status, r#"{"error":"produced_at_in_future"}"#.into()));
        }
        if transient_read {
            let event = FrozenUsageEvent::read(&original).unwrap();
            let receipt = json!({
                "receipt": {
                    "receipt_id": uuid::Uuid::new_v4().to_string(),
                    "event_id": event.event_id, "stream_id": event.stream_id,
                    "sequence": "1", "payload_digest": event.digest,
                    "accepted_at_ms": event.produced_at_ms.to_string(), "custody": "persisted"
                },
                "processing": {
                    "validation_status": "pending", "validation_reason": null,
                    "owner_status": "owner_unresolved", "financial_status": "nonbillable_shadow"
                }
            });
            replies.push((503, String::new()));
            replies.push((200, receipt.to_string()));
        } else if last == 503 {
            replies.push((404, String::new()));
        }
        let server = Server::new(replies).await;
        let tokens = ClientCredentialsProvider::new(
            &server.url,
            "fixture-client".into(),
            "fixture-secret".into(),
            ProducerScope::Usage,
        )
        .unwrap();
        let transport = http_for_test(server.url.clone(), tokens);
        let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), transport);
        for generation in 1..=4 {
            worker.sweep(&mut Default::default()).await.unwrap();
            let row = rows.find_one(key.clone()).await.unwrap().unwrap();
            assert_eq!(
                row.get_document("delivery")
                    .unwrap()
                    .get_i64("generation")
                    .unwrap(),
                generation
            );
            assert_eq!(row.get("payload"), original.get("payload"));
            assert_eq!(row.get("_id"), original.get("_id"));
            expire_claim(&f, &stream).await;
        }
        worker.sweep(&mut Default::default()).await.unwrap();
        let row = rows.find_one(key.clone()).await.unwrap().unwrap();
        let delivery = row.get_document("delivery").unwrap();
        assert_eq!(delivery.get_str("status").unwrap(), "held");
        assert_eq!(
            delivery.get_i64("generation").unwrap(),
            if last == 400 { 4 } else { 5 }
        );
        if transient_read {
            assert_eq!(delivery.get_str("reason").unwrap(), "opening_replay");
            let delay = delivery.get_datetime("due_at").unwrap().timestamp_millis()
                - delivery
                    .get_datetime("lease_until")
                    .unwrap()
                    .timestamp_millis();
            assert!((80_000..=84_000).contains(&delay));
            worker.sweep(&mut Default::default()).await.unwrap();
            assert_eq!(server.calls.lock().unwrap().len(), 14);
            expire_claim(&f, &stream).await;
            worker.sweep_one(&mut Default::default()).await.unwrap();
            let accepted = rows.find_one(key.clone()).await.unwrap().unwrap();
            let delivery = accepted.get_document("delivery").unwrap();
            assert_eq!(delivery.get_str("status").unwrap(), "accepted");
            assert_eq!(delivery.get_i64("generation").unwrap(), 6);
            assert_eq!(
                delivery
                    .get_document("receipt")
                    .unwrap()
                    .get_str("event_id")
                    .unwrap(),
                original.get_str("_id").unwrap()
            );
            assert_eq!(accepted.get("payload"), original.get("payload"));
        } else {
            assert_eq!(
                delivery.get_str("reason").unwrap(),
                if last == 400 {
                    "produced_at_in_future"
                } else {
                    "outcome_unknown"
                }
            );
            expire_claim(&f, &stream).await;
            worker.sweep(&mut Default::default()).await.unwrap();
        }
        assert!(!rows
            .find_one(doc! {"stream_id": &stream, "sequence": 2_i64})
            .await
            .unwrap()
            .unwrap()
            .contains_key("delivery"));
        {
            let calls = server.calls.lock().unwrap();
            let posts: Vec<_> = calls
                .iter()
                .filter(|call| call.0.ends_with("/usage-events"))
                .collect();
            assert_eq!(posts.len(), 4);
            for post in posts {
                assert_eq!(
                    post.2.as_bytes(),
                    original.get_binary_generic("payload").unwrap()
                );
            }
            assert_eq!(
                calls.len(),
                if transient_read {
                    15
                } else if last == 400 {
                    13
                } else {
                    14
                }
            );
        }
        f.db.drop().await.unwrap();
    }
}
