use super::*;
use cma_usage::delivery_sweep::EVENTS_PER_VISIT;
use futures_util::TryStreamExt;
use mongodb::bson::{spec::BinarySubtype, Binary};
use std::{
    collections::{BTreeMap, HashMap},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[derive(Default)]
struct Receiver {
    order: Mutex<HashMap<String, Vec<u64>>>,
    receipts: Mutex<HashMap<String, Receipt>>,
    refused: Mutex<Option<String>>,
}

#[async_trait::async_trait]
impl UsageTransport for Receiver {
    async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
        if self.refused.lock().unwrap().as_ref() == Some(&event.stream_id) {
            return Err(TransportError::InvalidRequest);
        }
        let mut order = self.order.lock().unwrap();
        let stream = order.entry(event.stream_id.clone()).or_default();
        assert_eq!(event.sequence, stream.len() as u64 + 1);
        stream.push(event.sequence);
        let receipt: Receipt = serde_json::from_value(json!({
            "receipt_id":uuid::Uuid::new_v4().to_string(), "event_id":event.event_id,
            "stream_id":event.stream_id, "sequence":event.sequence.to_string(),
            "payload_digest":event.digest, "accepted_at_ms":event.produced_at_ms.to_string(),
            "custody":"persisted"
        }))
        .unwrap();
        assert!(self
            .receipts
            .lock()
            .unwrap()
            .insert(event.event_id.clone(), receipt.clone())
            .is_none());
        Ok(receipt)
    }

    async fn receipt(&self, id: &str) -> Result<Option<Receipt>, TransportError> {
        Ok(self.receipts.lock().unwrap().get(id).cloned())
    }

    async fn cursor(&self, _: &str) -> Result<Option<Cursor>, TransportError> {
        Ok(None)
    }
}

async fn append_fixture_backlog(f: &Fixture, id: &str, total: i64) {
    let rows = f.db.collection::<Document>(OUTBOX);
    let template = rows
        .find_one(doc! {"stream_id":id,"sequence":2_i64})
        .await
        .unwrap()
        .unwrap();
    let mut previous = template.get_str("digest").unwrap().to_owned();
    let mut new_rows = Vec::new();
    for sequence in 3..=total {
        let event_id = uuid::Uuid::new_v4().to_string();
        let source_id = format!("fixture-{id}-{sequence}");
        let mut value: serde_json::Value =
            serde_json::from_slice(template.get_binary_generic("payload").unwrap()).unwrap();
        value["event_id"] = json!(event_id);
        value["sequence"] = json!(sequence.to_string());
        value["previous_event_digest"] = json!(previous);
        value["source_refs"][0]["id"] = json!(source_id);
        let bytes = serde_json_canonicalizer::to_vec(&value).unwrap();
        previous = records::hash(&bytes);
        let mut row = template.clone();
        row.insert("_id", event_id);
        row.insert("sequence", sequence);
        row.insert("source_id", source_id);
        row.insert(
            "payload",
            Binary {
                subtype: BinarySubtype::Generic,
                bytes,
            },
        );
        row.insert("digest", previous.clone());
        new_rows.push(row);
    }
    rows.insert_many(new_rows).await.unwrap();
}

async fn idle_inventory(f: &Fixture, count: u32) {
    let rows = f.db.collection::<Document>(STREAMS);
    let template = records::Stream::read(&rows.find_one(doc! {}).await.unwrap().unwrap()).unwrap();
    let idle = (0..count)
        .map(|index| {
            // Keep the idle entries at the start of the ordinary inventory walk.
            let mut stream = template.clone();
            stream.id = format!("00000000-0000-4000-8000-{index:012x}");
            stream.sandbox_id = format!("idle-{index}");
            stream.sequence = 0;
            stream.previous_digest = None;
            stream.projected_revision = None;
            stream.document().unwrap()
        })
        .collect::<Vec<_>>();
    rows.insert_many(idle).await.unwrap();
}

async fn drain_backlog(busy_count: usize, total: i64, idle_count: u32) {
    let fixture = Fixture::new(true).await;
    let receiver = Arc::new(Receiver::default());
    let mut busy = Vec::new();
    for index in 0..busy_count {
        let stream = delivery::stream(&fixture, &format!("busy-{index}")).await;
        append_fixture_backlog(&fixture, &stream, total).await;
        busy.push(stream);
    }
    let refused = delivery::stream(&fixture, "refused-neighbor").await;
    *receiver.refused.lock().unwrap() = Some(refused.clone());
    idle_inventory(&fixture, idle_count).await;
    let sender = UsageExporter::for_test(fixture.capture(), "a".repeat(64), receiver.clone());
    let rows = fixture.db.collection::<Document>(OUTBOX);
    let busy_filter = doc! {"stream_id":{"$in":busy.clone()}};
    let original = rows
        .find(busy_filter.clone())
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let expected: BTreeMap<_, _> = original
        .into_iter()
        .map(|row| (row.get_str("_id").unwrap().to_owned(), row))
        .collect();
    let mut after = crate::sandbox_usage_export::EventSweepCursor::default();
    let (page, _) = fixture.capture().waiting_streams("").await.unwrap();
    assert_eq!(page.len(), busy_count + 1);
    assert!(page.contains(&refused) && busy.iter().all(|id| page.contains(id)));
    let mut ticks = tokio::time::interval(Duration::from_secs(5));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let ticks_used = tokio::time::timeout(Duration::from_secs(599), async {
        let mut count = 0;
        loop {
            ticks.tick().await;
            count += 1;
            let before = receiver.order.lock().unwrap().clone();
            sender.sweep(&mut after).await.unwrap();
            let observed = receiver.order.lock().unwrap();
            for (id, receipts) in observed.iter() {
                let prior = before.get(id).map_or(0, Vec::len);
                assert!(receipts.len() - prior <= EVENTS_PER_VISIT as usize);
            }
            assert!(
                !observed.is_empty(),
                "waiting streams should precede the idle inventory"
            );
            if busy.iter().all(|id| {
                observed
                    .get(id)
                    .is_some_and(|events| events.len() == total as usize)
            }) {
                break count;
            }
        }
    })
    .await
    .expect("one worker must drain the backlog in under ten minutes");
    assert!(ticks_used < 120);
    let mut final_rows = rows.find(busy_filter).await.unwrap();
    let mut drained = 0;
    while let Some(mut row) = final_rows.try_next().await.unwrap() {
        let delivery = row.remove("delivery").unwrap();
        assert_eq!(
            delivery.as_document().unwrap().get_str("status").unwrap(),
            "accepted"
        );
        assert_eq!(&row, &expected[row.get_str("_id").unwrap()]);
        drained += 1;
    }
    assert_eq!(drained, expected.len());
    let held = rows
        .find_one(doc! {"stream_id":&refused,"sequence":1_i64})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        held.get_document("delivery")
            .unwrap()
            .get_str("reason")
            .unwrap(),
        "invalid_request"
    );
    assert!(rows
        .find_one(doc! {"stream_id":&refused,"sequence":2_i64,"delivery":{"$exists":false}})
        .await
        .unwrap()
        .is_some());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn five_busy_streams_drain_among_one_thousand_idle_streams() {
    drain_backlog(5, 200, 1_000).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_single_worker_drains_two_thousand_events_with_idle_and_refused_neighbors() {
    drain_backlog(1, 2_000, 402).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn waiting_hint_keeps_the_oldest_nonaccepted_event() {
    let fixture = Fixture::new(true).await;
    let blocked = delivery::stream(&fixture, "blocked-head").await;
    let due = delivery::stream(&fixture, "due-head").await;
    let capture = fixture.capture();
    let destination = "a".repeat(64);
    let attempt = capture
        .claim_delivery(&blocked, &destination)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(attempt.event.sequence, 1);
    assert!(capture
        .finish_delivery(&attempt, DeliveryOutcome::Hold("invalid_request"))
        .await
        .unwrap());
    let (page, _) = capture.waiting_streams("").await.unwrap();
    assert_eq!(page, [due.clone()]);

    let rows = fixture.db.collection::<Document>(OUTBOX);
    let inventory = fixture.db.collection::<Document>(STREAMS);
    let original = inventory
        .find_one(doc! {"_id":&due})
        .await
        .unwrap()
        .unwrap();
    inventory
        .update_one(
            doc! {"_id":&due},
            doc! {"$set":{
                "namespace":"another-namespace","record.namespace":"another-namespace"
            }},
        )
        .await
        .unwrap();
    let receiver = Arc::new(Receiver::default());
    let sender = UsageExporter::for_test(capture, destination, receiver.clone());
    sender.sweep(&mut Default::default()).await.unwrap();
    assert!(receiver.order.lock().unwrap().is_empty());
    inventory.delete_one(doc! {"_id":&due}).await.unwrap();
    sender.sweep(&mut Default::default()).await.unwrap();
    assert!(receiver.order.lock().unwrap().is_empty());
    inventory.insert_one(original).await.unwrap();
    sender.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(receiver.order.lock().unwrap()[&due], [1, 2]);
    assert_eq!(
        rows.count_documents(doc! {"stream_id":&blocked,"delivery.status":"accepted"})
            .await
            .unwrap(),
        0
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn slow_receipt_and_cursor_reads_still_allow_a_started_send() {
    struct SlowReceiver {
        receiver: Receiver,
        reads: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl UsageTransport for SlowReceiver {
        async fn receipt(&self, id: &str) -> Result<Option<Receipt>, TransportError> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(2_100)).await;
            self.receiver.receipt(id).await
        }

        async fn cursor(&self, _: &str) -> Result<Option<Cursor>, TransportError> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(2_100)).await;
            Ok(None)
        }

        async fn submit(&self, event: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
            self.receiver.submit(event).await
        }
    }

    let fixture = Fixture::new(true).await;
    let stream = delivery::stream(&fixture, "slow-healthy").await;
    let receiver = Arc::new(SlowReceiver {
        receiver: Receiver::default(),
        reads: AtomicUsize::new(0),
    });
    let sender = UsageExporter::for_test(fixture.capture(), "a".repeat(64), receiver.clone());
    sender.sweep(&mut Default::default()).await.unwrap();
    assert_eq!(receiver.reads.load(Ordering::Relaxed), 2);
    assert_eq!(receiver.receiver.order.lock().unwrap()[&stream], [1]);
    let rows = fixture.db.collection::<Document>(OUTBOX);
    assert_eq!(
        rows.count_documents(doc! {"stream_id":&stream,"delivery.status":"accepted"})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        rows.count_documents(
            doc! {"stream_id":&stream,"sequence":2_i64,"delivery":{"$exists":false}}
        )
        .await
        .unwrap(),
        1
    );
    fixture.db.drop().await.unwrap();
}
