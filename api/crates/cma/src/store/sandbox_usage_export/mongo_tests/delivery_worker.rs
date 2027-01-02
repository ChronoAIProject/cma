use super::*;
use crate::sandbox_usage_export::{
    Cursor, MissingRange, Receipt, TransportError, UsageExporter, UsageTransport,
};

mod compatibility;
mod opening_replay;
mod throughput;
use serde_json::json;

struct Inbox {
    receipts: Collection<Document>,
    submissions: Mutex<Vec<(String, Vec<u8>)>>,
    fail_stream: Mutex<Option<String>>,
    lose_reply: bool,
    cursor: Mutex<Option<Cursor>>,
}

impl Inbox {
    fn new(f: &Fixture, lose_reply: bool) -> Arc<Self> {
        Arc::new(Self {
            receipts: crate::store::durability::majority_collection(&f.db, "fixture_inbox"),
            submissions: Default::default(),
            fail_stream: Default::default(),
            lose_reply,
            cursor: Default::default(),
        })
    }
}

#[async_trait::async_trait]
impl UsageTransport for Inbox {
    async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
        self.submissions
            .lock()
            .unwrap()
            .push((event.event_id.clone(), event.payload.clone()));
        if self.fail_stream.lock().unwrap().as_ref() == Some(&event.stream_id) {
            return Err(TransportError::RateLimited(300));
        }
        let receipt: Receipt = serde_json::from_value(json!({"receipt_id":uuid::Uuid::new_v4().to_string(),
            "event_id":event.event_id,"stream_id":event.stream_id,"sequence":event.sequence.to_string(),
            "payload_digest":event.digest,"accepted_at_ms":event.produced_at_ms.to_string(),"custody":"persisted"})).unwrap();
        self.receipts.insert_one(doc! {"_id":&event.event_id,"receipt":mongodb::bson::serialize_to_bson(&receipt).unwrap()})
            .await.unwrap();
        if self.lose_reply {
            Err(TransportError::Unavailable)
        } else {
            Ok(receipt)
        }
    }
    async fn receipt(&self, event_id: &str) -> Result<Option<Receipt>, TransportError> {
        Ok(self
            .receipts
            .find_one(doc! {"_id":event_id})
            .await
            .unwrap()
            .map(|row| {
                mongodb::bson::deserialize_from_bson(row.get("receipt").unwrap().clone()).unwrap()
            }))
    }
    async fn cursor(&self, _: &str) -> Result<Option<Cursor>, TransportError> {
        Ok(self.cursor.lock().unwrap().clone())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_reply_after_majority_receipt_recovers_after_restart_without_second_submit() {
    let f = Fixture::new(true).await;
    delivery::stream(&f, "not-enrolled-owner").await;
    let inbox = Inbox::new(&f, true);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), inbox.clone());
    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 1);
    let row =
        f.db.collection::<Document>(OUTBOX)
            .find_one(doc! {"sequence":1_i64})
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        row.get_document("delivery")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "pending"
    );
    f.db.collection::<Document>(OUTBOX)
        .update_one(
            doc! {"_id":row.get_str("_id").unwrap()},
            doc! {"$set":{"delivery.due_at":mongodb::bson::DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let reopened = CaptureStore::open(&peer, f.db.name(), config())
        .await
        .unwrap();
    let recovered = Inbox::new(&f, false);
    UsageExporter::for_test(reopened, "a".repeat(64), recovered.clone())
        .sweep_one(&mut Default::default())
        .await
        .unwrap();
    assert!(recovered.submissions.lock().unwrap().is_empty());
    let accepted =
        f.db.collection::<Document>(OUTBOX)
            .find_one(doc! {"_id":row.get_str("_id").unwrap()})
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        accepted
            .get_document("delivery")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "accepted"
    );
    assert_eq!(row.get("payload"), accepted.get("payload"));
    assert_eq!(f.count(OUTBOX).await, 2);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn an_owner_retry_does_not_starve_other_streams_and_export_off_performs_no_io() {
    let f = Fixture::new(true).await;
    let failing = delivery::stream(&f, "not-enrolled").await;
    delivery::stream(&f, "zero-balance").await;
    delivery::stream(&f, "deleted-owner").await;
    let count = f.commands.lock().unwrap().len();
    assert!(UsageExporter::from_config(&f.store, None)
        .unwrap()
        .is_none());
    assert_eq!(f.commands.lock().unwrap().len(), count);
    let inbox = Inbox::new(&f, false);
    *inbox.fail_stream.lock().unwrap() = Some(failing);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), inbox.clone());
    let mut after = crate::sandbox_usage_export::EventSweepCursor::default();
    worker.sweep(&mut after).await.unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 5);
    assert_eq!(inbox.receipts.count_documents(doc! {}).await.unwrap(), 4);
    worker.sweep(&mut after).await.unwrap();
    assert!(after.waiting.is_empty() && after.inventory.is_empty());
    worker.sweep(&mut after).await.unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 5);
    assert_eq!(inbox.receipts.count_documents(doc! {}).await.unwrap(), 4);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn remote_maximum_and_holes_cannot_acknowledge_unreceipted_events() {
    let f = Fixture::new(true).await;
    let stream = delivery::stream(&f, "free-owner").await;
    let inbox = Inbox::new(&f, false);
    *inbox.cursor.lock().unwrap() = Some(observed_cursor(&stream, 0, None));
    UsageExporter::for_test(f.capture(), "a".repeat(64), inbox.clone())
        .sweep_one(&mut Default::default())
        .await
        .unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 1);
    assert_eq!(inbox.receipts.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(
        f.db.collection::<Document>(OUTBOX)
            .count_documents(doc! {"delivery.status":"accepted"})
            .await
            .unwrap(),
        1
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn acknowledged_streams_are_reconciled_and_remote_holes_preserve_receipts() {
    let f = Fixture::new(true).await;
    let stream = delivery::stream(&f, "free-owner").await;
    let inbox = Inbox::new(&f, false);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), inbox.clone());
    worker.sweep(&mut Default::default()).await.unwrap();
    worker.sweep(&mut Default::default()).await.unwrap();
    let rows = f.db.collection::<Document>(OUTBOX);
    let last = rows
        .find_one(doc! {"sequence":2_i64})
        .await
        .unwrap()
        .unwrap();
    let filter = doc! {"_id":last.get_str("_id").unwrap()};
    let due = doc! {"$set":{"delivery.due_at":mongodb::bson::DateTime::from_millis(0)}};
    *inbox.cursor.lock().unwrap() = Some(observed_cursor(
        &stream,
        2,
        Some(last.get_str("digest").unwrap().into()),
    ));
    rows.update_one(filter.clone(), due.clone()).await.unwrap();
    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 2);
    let good = rows.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        good.get_document("delivery")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "accepted"
    );
    *inbox.cursor.lock().unwrap() = Some(observed_cursor(&stream, 0, None));
    rows.update_one(filter.clone(), due).await.unwrap();
    worker.sweep(&mut Default::default()).await.unwrap();
    let held = rows.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        held.get_document("delivery")
            .unwrap()
            .get_str("status")
            .unwrap(),
        "held"
    );
    assert_eq!(
        held.get_document("delivery").unwrap().get("receipt"),
        good.get_document("delivery").unwrap().get("receipt")
    );
    assert_eq!(held.get("payload"), last.get("payload"));
    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(inbox.submissions.lock().unwrap().len(), 2);
    f.db.drop().await.unwrap();
}

fn observed_cursor(stream: &str, sequence: u64, digest: Option<String>) -> Cursor {
    Cursor {
        stream_id: stream.into(),
        contiguous_sequence: sequence.to_string(),
        validated_sequence: sequence.to_string(),
        highest_sequence: "2".into(),
        head_digest: digest.clone(),
        validated_head_digest: digest,
        missing_ranges: if sequence == 0 {
            vec![MissingRange {
                from: "1".into(),
                through: "1".into(),
            }]
        } else {
            vec![]
        },
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn new_usage_receipts_prompt_standing_for_the_persisted_payer() {
    use layer2_core::SubjectId;
    use tokio::sync::mpsc::{self, error::TryRecvError};

    let f = Fixture::new(true).await;
    let inbox = Inbox::new(&f, true);
    let stream = delivery::stream(&f, "fixture-payer").await;
    let (sender, mut receiver) = mpsc::channel(1);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), inbox.clone())
        .with_credit_receipts(config().owner_issuer, sender.clone());
    let rows = f.db.collection::<Document>(OUTBOX);
    let first = doc! { "stream_id": &stream, "sequence": 1_i64 };
    let due = doc! { "$set": { "delivery.due_at": mongodb::bson::DateTime::from_millis(0) } };

    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
        rows.count_documents(doc! { "stream_id": &stream, "delivery.status": "accepted" })
            .await
            .unwrap(),
        0
    );

    rows.update_one(first, due.clone()).await.unwrap();
    worker.sweep_one(&mut Default::default()).await.unwrap();
    assert_eq!(
        receiver.try_recv().unwrap(),
        SubjectId::new("fixture-payer")
    );
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(inbox.submissions.lock().unwrap().len(), 1);

    // A full hint queue cannot prevent acknowledging the next usage receipt.
    sender.try_send(SubjectId::new("existing-hint")).unwrap();
    let live = Inbox::new(&f, false);
    let worker = UsageExporter::for_test(f.capture(), "a".repeat(64), live.clone())
        .with_credit_receipts(config().owner_issuer, sender.clone());
    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(
        receiver.try_recv().unwrap(),
        SubjectId::new("existing-hint")
    );
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
        rows.count_documents(doc! { "stream_id": &stream, "delivery.status": "accepted" })
            .await
            .unwrap(),
        2
    );

    let second = doc! { "stream_id": &stream, "sequence": 2_i64 };
    let last = rows.find_one(second.clone()).await.unwrap().unwrap();
    *live.cursor.lock().unwrap() = Some(observed_cursor(
        &stream,
        2,
        Some(last.get_str("digest").unwrap().into()),
    ));
    rows.update_one(second, due).await.unwrap();
    worker.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(live.submissions.lock().unwrap().len(), 1);

    let foreign_stream = delivery::stream(&f, "another-payer").await;
    let foreign = UsageExporter::for_test(f.capture(), "a".repeat(64), Inbox::new(&f, false))
        .with_credit_receipts("https://other.example".into(), sender);
    foreign.sweep_one(&mut Default::default()).await.unwrap();
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
        rows.count_documents(doc! { "stream_id": &foreign_stream, "delivery.status": "accepted" })
            .await
            .unwrap(),
        1
    );
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_displaced_usage_claim_cannot_prompt_a_standing_read() {
    use layer2_core::SubjectId;
    use tokio::sync::mpsc::{self, error::TryRecvError};

    struct Takeover {
        inbox: Arc<Inbox>,
        outbox: Collection<Document>,
        successor: CaptureStore,
        destination: String,
    }

    #[async_trait::async_trait]
    impl UsageTransport for Takeover {
        async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
            let receipt = self.inbox.submit(event).await?;
            self.outbox
                .update_one(
                    doc! { "_id": &event.event_id },
                    doc! { "$set": {
                        "delivery.due_at": mongodb::bson::DateTime::from_millis(0),
                        "delivery.lease_until": mongodb::bson::DateTime::from_millis(0),
                    } },
                )
                .await
                .unwrap();
            let replacement = self
                .successor
                .claim_delivery(&event.stream_id, &self.destination)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(replacement.event.event_id, event.event_id);
            assert_eq!(replacement.generation, 2);
            Ok(receipt)
        }

        async fn receipt(&self, event: &str) -> Result<Option<Receipt>, TransportError> {
            self.inbox.receipt(event).await
        }

        async fn cursor(&self, stream: &str) -> Result<Option<Cursor>, TransportError> {
            self.inbox.cursor(stream).await
        }
    }

    let f = Fixture::new(true).await;
    let stream = delivery::stream(&f, "fixture-payer").await;
    let rows = f.db.collection::<Document>(OUTBOX);
    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let capture = CaptureStore::open(&peer, f.db.name(), config())
        .await
        .unwrap();
    let destination = "a".repeat(64);
    let inbox = Inbox::new(&f, false);
    let takeover = Arc::new(Takeover {
        inbox: inbox.clone(),
        outbox: rows.clone(),
        successor: capture.clone(),
        destination: destination.clone(),
    });

    let (sender, mut receiver) = mpsc::channel(1);
    let worker = UsageExporter::for_test(f.capture(), destination.clone(), takeover)
        .with_credit_receipts(config().owner_issuer, sender.clone());
    worker.sweep(&mut Default::default()).await.unwrap();
    let first = doc! { "stream_id": &stream, "sequence": 1_i64 };
    let row = rows.find_one(first.clone()).await.unwrap().unwrap();
    let delivery = row.get_document("delivery").unwrap();
    assert_eq!(delivery.get_i64("generation").unwrap(), 2);
    assert_eq!(delivery.get_str("status").unwrap(), "pending");
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));

    rows.update_one(
        first,
        doc! { "$set": {
            "delivery.due_at": mongodb::bson::DateTime::from_millis(0),
            "delivery.lease_until": mongodb::bson::DateTime::from_millis(0),
        } },
    )
    .await
    .unwrap();
    let recovered = UsageExporter::for_test(capture, destination, inbox.clone())
        .with_credit_receipts(config().owner_issuer, sender);
    recovered.sweep_one(&mut Default::default()).await.unwrap();
    assert_eq!(
        receiver.try_recv().unwrap(),
        SubjectId::new("fixture-payer")
    );
    assert_eq!(inbox.submissions.lock().unwrap().len(), 1);
    f.db.drop().await.unwrap();
}
