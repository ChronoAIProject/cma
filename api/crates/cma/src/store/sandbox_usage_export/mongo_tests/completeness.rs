use super::*;
use cma_usage::completeness_contract::{Basis, Statement};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completeness_outbox_binds_the_actual_projection_and_keeps_retry_bytes() {
    let mut fixture = Fixture::new(true).await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled.clone()))
        .await
        .unwrap();
    let parent = fixture.parent("unfunded-owner").await;
    let capture = fixture.capture();
    capture
        .project_one(&source_id(&parent, 1), now())
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    let id = source_id(&parent, 2);
    let (first, second) = tokio::join!(
        capture.project_one(&id, now()),
        capture.project_one(&id, now())
    );
    assert_eq!(
        [first.unwrap(), second.unwrap()]
            .into_iter()
            .filter(|success| *success)
            .count(),
        1
    );
    let streams = capture.completeness_source_page("").await.unwrap();
    assert_eq!(streams.len(), 1);
    assert!(capture.backfill_completeness(&streams[0]).await.unwrap());
    let pending = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(pending.len(), 1);
    let destination = "a".repeat(64);
    let attempt = capture
        .claim_completeness(&pending[0], &destination)
        .await
        .unwrap()
        .unwrap();
    let statement =
        Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
    assert_eq!(statement.basis, Basis::Allocated);
    assert_eq!(statement.sandbox_id, parent.id.as_str());
    assert_eq!(statement.timeline.len(), 1);
    assert_eq!(statement.facts.len(), 1);
    let actual = fixture
        .db
        .collection::<Document>(OUTBOX)
        .find_one(doc! {"_id":&statement.facts[0].event_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        actual.get_str("digest").unwrap(),
        statement.facts[0].event_digest
    );
    assert_eq!(
        statement.positions[0].digest,
        statement.facts[0].event_digest
    );
    let reopened = CaptureStore::open(&fixture.client, fixture.db.name(), enabled)
        .await
        .unwrap();
    assert!(!reopened.project_one(&id, now() + 1).await.unwrap());
    assert_eq!(
        reopened.completeness_delivery_page("").await.unwrap(),
        pending
    );
    assert!(reopened
        .claim_completeness(&pending[0], &destination)
        .await
        .unwrap()
        .is_none());
    let receipt = CompletenessReceipt {
        statement_id: attempt.id.clone(),
        receipt_id: uuid::Uuid::new_v4().to_string(),
        statement_digest: attempt.digest.clone(),
        accepted_at_ms: (now() * 1000).to_string(),
        custody: "persisted".into(),
    };
    reopened
        .finish_completeness(&attempt, CompletenessResult::Accepted(receipt))
        .await
        .unwrap();
    assert!(reopened
        .claim_completeness(&pending[0], &destination)
        .await
        .unwrap()
        .is_none());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completeness_backfills_retained_minutes_and_serializes_with_new_capture() {
    let mut fixture = Fixture::new(true).await;
    let parent = fixture.parent("retained-owner").await;
    let old = fixture.capture();
    old.project_one(&source_id(&parent, 1), now())
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    old.project_one(&source_id(&parent, 2), now())
        .await
        .unwrap();
    assert!(old.completeness_delivery_page("").await.unwrap().is_empty());
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let capture = fixture.capture();
    let streams = capture.completeness_source_page("").await.unwrap();
    let stream = &streams[0];
    let (published, checkpoint) = tokio::join!(
        capture.backfill_completeness(stream),
        fixture
            .store
            .checkpoint_usage_one(parent.id.as_str(), TWO_MINUTES)
    );
    if checkpoint.is_err() {
        fixture
            .store
            .checkpoint_usage_one(parent.id.as_str(), TWO_MINUTES)
            .await
            .unwrap();
    }
    capture
        .project_one(&source_id(&parent, 3), now())
        .await
        .unwrap();
    // A racing capture may postpone publication. Each closed minute is emitted
    // exactly once, from the actual retained source after the writers settle.
    let _ = published;
    while capture.backfill_completeness(stream).await.unwrap() {}
    let pending = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(pending.len(), 2);
    let mut minutes = std::collections::BTreeSet::new();
    for id in pending {
        let attempt = capture
            .claim_completeness(&id, &"a".repeat(64))
            .await
            .unwrap()
            .unwrap();
        let statement =
            Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
        assert_eq!(statement.timeline.len(), 1);
        assert_eq!(statement.revision.0, 1);
        minutes.insert(statement.minute_start_ms);
        capture
            .finish_completeness(
                &attempt,
                CompletenessResult::Accepted(receipt_for(&attempt)),
            )
            .await
            .unwrap();
    }
    assert_eq!(minutes.len(), 2);
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completeness_pending_fragment_survives_progress_and_retry_after_restart() {
    let mut fixture = Fixture::new(true).await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled.clone()))
        .await
        .unwrap();
    let parent = fixture.parent("retained-fixture").await;
    let capture = fixture.capture();
    capture
        .project_one(&source_id(&parent, 1), now())
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    capture
        .project_one(&source_id(&parent, 2), now())
        .await
        .unwrap();
    let stream = capture
        .completeness_source_page("")
        .await
        .unwrap()
        .remove(0);
    // This synthetic database models a projected fragment temporarily absent
    // from retained custody, then repaired with its original immutable bytes.
    let events = fixture.db.collection::<Document>(OUTBOX);
    let missing = events
        .find_one_and_delete(doc! {"source_id":source_id(&parent,2),"part":0_i64})
        .await
        .unwrap()
        .unwrap();
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    let outcomes = fixture.db.collection::<Document>(INVENTORY);
    let pending = outcomes
        .find_one(doc! {"_id.usage_completeness_outcome_v1":{"$exists":true}})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.get_str("status").unwrap(), "pending");
    assert_eq!(
        pending.get_str("reason").unwrap(),
        "projected_event_missing"
    );
    assert!(capture
        .completeness_delivery_page("")
        .await
        .unwrap()
        .is_empty());
    events.insert_one(missing).await.unwrap();
    outcomes
        .update_many(
            doc! {"_id.usage_completeness_retry_v1":{"$exists":true}},
            doc! {"$set":{"due_at":mongodb::bson::DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    let reopened = CaptureStore::open(&fixture.client, fixture.db.name(), enabled)
        .await
        .unwrap();
    assert!(reopened.backfill_completeness(&stream).await.unwrap());
    let outcome = outcomes
        .find_one(doc! {"_id":pending.get_document("_id").unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.get_str("status").unwrap(), "staged");
    assert_eq!(outcome.get_i64("attempts").unwrap(), 2);
    assert_eq!(
        reopened.completeness_delivery_page("").await.unwrap().len(),
        1
    );
    assert!(!reopened.backfill_completeness(&stream).await.unwrap());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completeness_unproved_historical_scope_retains_held_outcome() {
    use futures_util::TryStreamExt;
    let mut fixture = Fixture::new(false).await;
    // A retained Sandbox predates the usage ledger. Its first captured
    // baseline establishes the runtime binding at a mid-minute boundary.
    let mut parent = sandbox(layer2_core::SandboxId::generate().as_str());
    parent.owner = layer2_core::SubjectId::new("historical-owner");
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-fixture".into(),
        runtime_version: "image-fixture".into(),
        bound_at: NOW.into(),
        boot_id: None,
        provision_generation: Some(1),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    fixture.prepare().await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .with_usage_capture(Some(enabled.clone()))
        .await
        .unwrap();
    let capture = fixture.capture();
    capture
        .baseline(&fixture.store, "2026-09-05T00:00:30Z", 1)
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    let rows = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find(doc! {})
        .sort(doc! {"revision":1})
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert!(capture
            .project_one(row.get_str("_id").unwrap(), now())
            .await
            .unwrap());
    }
    let stream = capture
        .completeness_source_page("")
        .await
        .unwrap()
        .remove(0);
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    let reopened = CaptureStore::open(&fixture.client, fixture.db.name(), enabled)
        .await
        .unwrap();
    let outcome = fixture
        .db
        .collection::<Document>(INVENTORY)
        .find_one(doc! {"_id.usage_completeness_outcome_v1":{"$exists":true}})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.get_str("status").unwrap(), "held");
    assert_eq!(outcome.get_str("reason").unwrap(), "unproved_scope_start");
    assert!(!reopened.backfill_completeness(&stream).await.unwrap());
    assert!(reopened
        .completeness_delivery_page("")
        .await
        .unwrap()
        .is_empty());
    fixture.db.drop().await.unwrap();
}

fn receipt_for(attempt: &CompletenessAttempt) -> CompletenessReceipt {
    CompletenessReceipt {
        statement_id: attempt.id.clone(),
        receipt_id: uuid::Uuid::new_v4().to_string(),
        statement_digest: attempt.digest.clone(),
        accepted_at_ms: (now() * 1000).to_string(),
        custody: "persisted".into(),
    }
}

struct StatementInbox {
    rows: Collection<Document>,
    requests: Mutex<Vec<(String, Vec<u8>)>>,
}

#[async_trait::async_trait]
impl crate::sandbox_usage_export::UsageTransport for StatementInbox {
    async fn submit(
        &self,
        _: &FrozenUsageEvent,
    ) -> Result<crate::sandbox_usage_export::Receipt, crate::sandbox_usage_export::TransportError>
    {
        unreachable!("this fixture exercises only the statement sweep")
    }
    async fn receipt(
        &self,
        _: &str,
    ) -> Result<
        Option<crate::sandbox_usage_export::Receipt>,
        crate::sandbox_usage_export::TransportError,
    > {
        unreachable!("this fixture exercises only the statement sweep")
    }
    async fn cursor(
        &self,
        _: &str,
    ) -> Result<
        Option<crate::sandbox_usage_export::Cursor>,
        crate::sandbox_usage_export::TransportError,
    > {
        unreachable!("this fixture exercises only the statement sweep")
    }
    async fn submit_completeness(
        &self,
        attempt: &CompletenessAttempt,
    ) -> Result<CompletenessReceipt, crate::sandbox_usage_export::TransportError> {
        use crate::sandbox_usage_export::TransportError::{Conflict, Unavailable};
        self.requests
            .lock()
            .unwrap()
            .push((attempt.id.clone(), attempt.payload.clone()));
        if let Some(existing) = self.rows.find_one(doc! {"_id":&attempt.id}).await.unwrap() {
            if existing.get_binary_generic("canonical").unwrap() != &attempt.payload {
                return Err(Conflict);
            }
            return Ok(mongodb::bson::deserialize_from_bson(
                existing.get("receipt").unwrap().clone(),
            )
            .unwrap());
        }
        let receipt = receipt_for(attempt);
        self.rows.insert_one(doc! {"_id":&attempt.id, "canonical":mongodb::bson::Binary {
            subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: attempt.payload.clone(),
        }, "receipt":records::encode(&receipt).unwrap()}).await.unwrap();
        // The receiver reached majority custody before the reply was lost.
        Err(Unavailable)
    }
    async fn completeness_receipt(
        &self,
        id: &str,
    ) -> Result<Option<CompletenessReceipt>, crate::sandbox_usage_export::TransportError> {
        Ok(self
            .rows
            .find_one(doc! {"_id":id})
            .await
            .unwrap()
            .map(|row| {
                mongodb::bson::deserialize_from_bson(row.get("receipt").unwrap().clone()).unwrap()
            }))
    }
}

async fn statements_for(
    fixture: &Fixture,
    capture: &CaptureStore,
    parent: &Sandbox,
) -> (String, String, String) {
    assert!(capture
        .project_one(&source_id(parent, 1), now())
        .await
        .unwrap());
    for (revision, cutoff) in [(2, MINUTE), (3, TWO_MINUTES)] {
        fixture
            .store
            .checkpoint_usage_one(parent.id.as_str(), cutoff)
            .await
            .unwrap();
        assert!(capture
            .project_one(&source_id(parent, revision), now())
            .await
            .unwrap());
    }
    let stream = fixture
        .db
        .collection::<Document>(STREAMS)
        .find_one(doc! {"sandbox_id":parent.id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .get_str("_id")
        .unwrap()
        .to_owned();
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    // The reopened capture store can belong to an independent MongoDB client.
    let mut session = capture.client.start_session().await.unwrap();
    let opened = layer2_core::sandbox_usage::timestamp(NOW).unwrap();
    let first = capture
        .retained_statement(&mut session, &stream, opened, Basis::Allocated)
        .await
        .unwrap_or_else(|_| panic!("read first statement for {}", parent.id))
        .unwrap()
        .statement_id;
    let second = capture
        .retained_statement(&mut session, &stream, opened + 60, Basis::Allocated)
        .await
        .unwrap_or_else(|_| panic!("read second statement for {}", parent.id))
        .unwrap()
        .statement_id;
    (stream, first, second)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn usage_statement_freeze_survives_crash_lost_reply_and_stream_conflict() {
    use crate::sandbox_usage_export::{TransportError, UsageExporter, UsageTransport};
    use mongodb::bson::DateTime;
    let mut fixture = Fixture::new(true).await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .with_usage_capture(Some(enabled.clone()))
        .await
        .unwrap();
    let parent = fixture.parent("statement-fixture").await;
    let capture = fixture.capture();
    let (stream, first, second) = statements_for(&fixture, &capture, &parent).await;
    let destination = "a".repeat(64);
    let inbox = Arc::new(StatementInbox {
        rows: crate::store::durability::majority_collection(&fixture.db, "fixture_statement_inbox"),
        requests: Mutex::new(Vec::new()),
    });
    let crashed = capture
        .claim_completeness_at(&first, &destination, DateTime::from_millis(1))
        .await
        .unwrap()
        .unwrap();
    let frozen = crashed.payload.clone();
    assert!(inbox.requests.lock().unwrap().is_empty());
    drop(crashed);
    drop(capture);

    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let restarted = CaptureStore::open(&peer, fixture.db.name(), enabled.clone())
        .await
        .unwrap();
    assert!(restarted
        .claim_completeness(&second, &destination)
        .await
        .unwrap()
        .is_none());
    let attempt = restarted
        .claim_completeness_at(&first, &destination, DateTime::from_millis(120_001))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(attempt.payload, frozen);
    assert!(matches!(
        inbox.submit_completeness(&attempt).await,
        Err(TransportError::Unavailable)
    ));
    let again = inbox.submit_completeness(&attempt).await.unwrap();
    assert_eq!(
        again.receipt_id,
        inbox
            .completeness_receipt(&first)
            .await
            .unwrap()
            .unwrap()
            .receipt_id
    );
    drop(attempt);
    drop(restarted);

    let reopened = CaptureStore::open(&peer, fixture.db.name(), enabled.clone())
        .await
        .unwrap();
    let worker = UsageExporter::for_test(reopened.clone(), destination.clone(), inbox.clone());
    let mut after = reopened
        .completeness_delivery_page("")
        .await
        .unwrap()
        .into_iter()
        .take_while(|candidate| candidate < &first)
        .last()
        .unwrap_or_default();
    worker.sweep_completeness(&mut after).await.unwrap();
    assert_eq!(
        *inbox.requests.lock().unwrap(),
        [(first.clone(), frozen.clone()), (first, frozen)]
    );
    assert_eq!(inbox.rows.count_documents(doc! {}).await.unwrap(), 1);

    // The double reports the same statement ID under different retained bytes.
    // The next sweep reads that receipt and records a durable stream hold.
    let second_attempt = reopened
        .claim_completeness_at(&second, &destination, DateTime::from_millis(1))
        .await
        .unwrap()
        .unwrap();
    let mut changed = second_attempt.clone();
    changed.payload.push(b' ');
    changed.digest = records::hash(&changed.payload);
    assert!(matches!(
        inbox.submit_completeness(&changed).await,
        Err(TransportError::Unavailable)
    ));
    assert!(matches!(
        inbox.submit_completeness(&second_attempt).await,
        Err(TransportError::Conflict)
    ));
    let mut after = reopened
        .completeness_delivery_page("")
        .await
        .unwrap()
        .into_iter()
        .take_while(|candidate| candidate < &second)
        .last()
        .unwrap_or_default();
    worker.sweep_completeness(&mut after).await.unwrap();
    drop(worker);
    drop(reopened);

    let reloaded = CaptureStore::open(&peer, fixture.db.name(), enabled)
        .await
        .unwrap();
    assert!(reloaded
        .claim_delivery(&stream, &destination)
        .await
        .unwrap()
        .is_none());
    let other = fixture.parent("other-statement-fixture").await;
    let (other_stream, first_other, second_other) =
        statements_for(&fixture, &reloaded, &other).await;
    let pending = reloaded
        .claim_completeness(&first_other, &destination)
        .await
        .unwrap()
        .unwrap();
    reloaded
        .finish_completeness(&pending, CompletenessResult::WaitForPredecessor(5))
        .await
        .unwrap();
    assert!(reloaded
        .claim_completeness(&second_other, &destination)
        .await
        .unwrap()
        .is_some());
    assert!(reloaded
        .claim_delivery(&other_stream, &destination)
        .await
        .unwrap()
        .is_some());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_statement_closes_without_waiting_for_the_next_capture() {
    let mut fixture = Fixture::new(true).await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let parent = fixture.parent("projected-prefix-fixture").await;
    let capture = fixture.capture();
    let begin = layer2_core::sandbox_usage::timestamp(NOW).unwrap();
    let stream = capture
        .completeness_source_page("")
        .await
        .unwrap()
        .remove(0);
    for (revision, time) in [(1, NOW), (2, MINUTE)] {
        if revision == 2 {
            fixture
                .store
                .checkpoint_usage_one(parent.id.as_str(), time)
                .await
                .unwrap();
        }
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), "2026-09-05T02:00:07Z")
        .await
        .unwrap();
    let next_capture = source_id(&parent, 3);
    assert!(capture.project_one(&next_capture, now()).await.unwrap());
    let pending_capture = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id": &next_capture})
        .await
        .unwrap()
        .unwrap();
    assert!(!pending_capture.get_bool("complete").unwrap());
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    assert!(!capture.backfill_completeness(&stream).await.unwrap());
    let pending = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(pending.len(), 1);
    let attempt = capture
        .claim_completeness(&pending[0], &"a".repeat(64))
        .await
        .unwrap()
        .unwrap();
    let statement =
        Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
    assert_eq!(statement.minute_start_ms.0, begin * 1000);
    assert_eq!(statement.scope.end_ms.0, (begin + 60) * 1000);
    assert_eq!(statement.capture_revision.0, 2);
    assert_eq!(statement.projected_revision.0, 2);
    assert_eq!(statement.timeline.len(), 1);
    assert_eq!(statement.facts.len(), 1);
    let raw = fixture
        .db
        .collection::<Document>(OUTBOX)
        .find_one(doc! {"_id":&statement.facts[0].event_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        statement.positions[0].sequence.0,
        u64::try_from(raw.get_i64("sequence").unwrap()).unwrap()
    );
    assert_eq!(
        statement.positions[0].digest,
        raw.get_str("digest").unwrap()
    );
    assert!(capture.project_one(&next_capture, now()).await.unwrap());
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn empty_source_revision_advances_the_closed_minute_without_owning_a_slice() {
    let mut fixture = Fixture::new(true).await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let parent = fixture.parent("same-second-fixture").await;
    let capture = fixture.capture();
    let pivot = "2026-09-05T00:00:30Z";
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), pivot)
        .await
        .unwrap();
    fixture
        .store
        .append_sandbox_event(
            &parent.id,
            pivot.into(),
            SandboxEventKind::WorkspaceCreated {
                workspace_id: layer2_core::WorkspaceId::generate(),
            },
        )
        .await
        .unwrap();
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    for revision in 1..=4 {
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    let empty = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id":source_id(&parent, 3)})
        .await
        .unwrap()
        .unwrap();
    let empty = super::super::project::read_capture(&empty).unwrap();
    assert_eq!(empty.source.started_at, empty.source.ended_at);
    let stream = capture
        .completeness_source_page("")
        .await
        .unwrap()
        .remove(0);
    assert!(capture.backfill_completeness(&stream).await.unwrap());
    let pending = capture.completeness_delivery_page("").await.unwrap();
    assert_eq!(pending.len(), 1);
    let attempt = capture
        .claim_completeness(&pending[0], &"a".repeat(64))
        .await
        .unwrap()
        .unwrap();
    let statement =
        Statement::from_value(serde_json::from_slice(&attempt.payload).unwrap()).unwrap();
    assert_eq!(statement.projected_revision.0, 4);
    assert_eq!(
        statement
            .timeline
            .iter()
            .map(|slice| slice.source_revision.0)
            .collect::<Vec<_>>(),
        [2, 4]
    );
    assert_eq!(
        statement.timeline[0].interval.end_ms,
        statement.timeline[1].interval.start_ms
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn two_clients_record_the_same_closed_usage_minute_once() {
    use crate::store::sandbox_usage::checkpoint::{
        UsageCheckpointAuthority, UsageCheckpointOutcome,
    };
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("minute-fixture").await;
    let id = parent.id.as_str();
    let row = fixture
        .db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap();
    let authority = UsageCheckpointAuthority::read(&row).unwrap();
    let peer_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let peer = MongoSandboxStore::open(&peer_client, fixture.db.name())
        .await
        .unwrap()
        .with_usage_capture(Some(config()))
        .await
        .unwrap();
    let cutoff = layer2_core::seconds_from_rfc3339(MINUTE).unwrap();
    let (first, second) = tokio::join!(
        fixture
            .store
            .checkpoint_usage_minute(id, cutoff, &authority),
        peer.checkpoint_usage_minute(id, cutoff, &authority),
    );
    let outcomes = [first.unwrap(), second.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, UsageCheckpointOutcome::Recorded(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, UsageCheckpointOutcome::Unchanged))
            .count(),
        1
    );
    assert!(matches!(
        peer.checkpoint_usage_minute(id, cutoff, &authority)
            .await
            .unwrap(),
        UsageCheckpointOutcome::Unchanged
    ));
    assert_eq!(
        fixture
            .db
            .collection::<Document>("sandbox_usage_events")
            .count_documents(doc! {"sandbox_id":id,"ended_at":cutoff as i64})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        fixture
            .db
            .collection::<Document>(CAPTURES)
            .count_documents(doc! {"sandbox_id":id,"record.source.ended_at":cutoff as i64})
            .await
            .unwrap(),
        1
    );
    fixture.db.drop().await.unwrap();
}
