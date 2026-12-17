use super::*;
use layer2_core::{Authorization, Caller, Capability};
use mongodb::event::{command::CommandEvent, EventHandler};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

#[derive(Clone, Copy, Debug)]
enum ExpiryPhase {
    BeforeRows,
    AfterRows,
    DeadlineOnly,
}

async fn ready(store: &ReportingStore, count: usize, at: u64) -> Report {
    let states: Vec<_> = (0..count).map(|n| state(n, at - 60)).collect();
    if !states.is_empty() {
        seed(store, &states).await;
    }
    let mut report = store
        .submit(
            scope("operator", true),
            ReportInput::default().validate(at).unwrap(),
            at,
        )
        .await
        .unwrap();
    let lease = store
        .claim_report("report:0", "expiry-test")
        .await
        .unwrap()
        .unwrap();
    let rows: Vec<_> = states.iter().map(fixture_row).collect();
    if !rows.is_empty() {
        store
            .write_report_chunk(&lease, &rows, vec![])
            .await
            .unwrap();
    }
    report.summary = Some(Summary {
        sandbox_count: count as u64,
        ..Default::default()
    });
    store
        .finish_report(&lease, report.clone(), true)
        .await
        .unwrap();
    store
        .report(&report.scope, &report.report_id, at)
        .await
        .unwrap()
}

fn page_query(cursor: Option<String>) -> PageQuery {
    PageQuery {
        limit: Some(1),
        cursor,
        sort: Sort::Name,
        order: Order::Asc,
    }
}

fn caller() -> Caller {
    Caller::new(
        SubjectId("operator".into()),
        Authorization::new([Capability::ReadAllSandboxes]),
    )
}

async fn interrupt_page(
    writer: Arc<ReportingStore>,
    report: &Report,
    phase: ExpiryPhase,
) -> (Arc<MetricsService>, Arc<AtomicBool>) {
    let mut reader = (*writer).clone();
    let observed = Arc::new(AtomicBool::new(false));
    let reached = observed.clone();
    let request_id = Arc::new(AtomicI32::new(0));
    let report_id = report.report_id.clone();
    let expires_at = report.expires_at;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let interrupt = match event {
            CommandEvent::Started(event) if event.command.get_str("find").ok() == Some(ROWS) => {
                request_id.store(event.request_id, Ordering::SeqCst);
                !matches!(phase, ExpiryPhase::AfterRows)
            }
            CommandEvent::Succeeded(event) if matches!(phase, ExpiryPhase::AfterRows) => {
                event.command_name == "find"
                    && event.request_id == request_id.load(Ordering::SeqCst)
            }
            _ => false,
        };
        if !interrupt {
            return;
        }
        // The driver dispatches async handlers in the background. Hold the
        // synchronous callback until cleanup on the other client has committed.
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                assert!(!reached.swap(true, Ordering::SeqCst));
                let at = now();
                // Set the stored deadline at the barrier while the reader still
                // holds its original descriptor. Keep this independent of wall-clock waits.
                let deadline = if matches!(phase, ExpiryPhase::DeadlineOnly) {
                    doc! {"retire_after":at as i64}
                } else {
                    doc! {"logical_expires_at":1_i64}
                };
                let changed = writer
                    .collection(JOBS)
                    .update_one(doc! {"_id":&report_id}, doc! {"$set":deadline})
                    .await
                    .unwrap();
                assert_eq!(changed.matched_count, 1);
                if !matches!(phase, ExpiryPhase::DeadlineOnly) {
                    writer.prune_cache(at).await.unwrap();
                }
                let parent = writer
                    .collection(JOBS)
                    .find_one(doc! {"_id":&report_id})
                    .await
                    .unwrap()
                    .unwrap();
                let count = writer
                    .collection(ROWS)
                    .count_documents(doc! {"report_id":&report_id})
                    .await
                    .unwrap();
                if matches!(phase, ExpiryPhase::DeadlineOnly) {
                    assert_eq!(parent.get_str("state").unwrap(), "ready");
                    assert!(count > 0);
                } else {
                    assert_eq!(parent.get_str("state").unwrap(), "retired");
                    assert_eq!(count, 0);
                }
                assert!(
                    expires_at > now(),
                    "the reader still holds an unexpired descriptor"
                );
            })
        });
    }));
    let client = Client::with_options(options).unwrap();
    reader.persistence = reader.persistence.with_client(client);
    (MetricsService::new(Arc::new(reader)), observed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn report_pages_recheck_expiry_and_cleanup_before_returning() {
    for (count, continuation, phase) in [
        (1, false, ExpiryPhase::BeforeRows),
        (2, false, ExpiryPhase::BeforeRows),
        (2, true, ExpiryPhase::BeforeRows),
        (0, false, ExpiryPhase::BeforeRows),
        (2, false, ExpiryPhase::AfterRows),
        (2, true, ExpiryPhase::AfterRows),
        (1, false, ExpiryPhase::DeadlineOnly),
    ] {
        let store = fixture().await;
        let at = now();
        let report = ready(&store, count, at).await;
        let service = MetricsService::new(store.clone());
        let first = service
            .page(&caller(), true, &report.report_id, page_query(None), at)
            .await
            .unwrap();
        assert_eq!(first.total_count, count as u64);
        assert_eq!(first.items.len(), count.min(1));
        assert_eq!(first.next.is_some(), count > 1);
        let cursor = continuation.then(|| first.next.unwrap());
        if continuation {
            let last = service
                .page(
                    &caller(),
                    true,
                    &report.report_id,
                    page_query(cursor.clone()),
                    at,
                )
                .await
                .unwrap();
            assert_eq!(last.items.len(), 1);
            assert_eq!(last.total_count, count as u64);
            assert!(last.next.is_none());
        }
        let (interrupted, observed) = interrupt_page(store.clone(), &report, phase).await;
        let result = interrupted
            .page(
                &caller(),
                true,
                &report.report_id,
                page_query(cursor),
                at - 1,
            )
            .await;
        assert!(observed.load(Ordering::SeqCst), "{phase:?}");
        assert!(
            matches!(result, Err(MetricsError::Expired)),
            "count={count}, continuation={continuation}, {phase:?}: {result:?}"
        );
        store.db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn report_pages_reject_an_expired_request_at_entry() {
    let store = fixture().await;
    let report = ready(&store, 1, now()).await;
    let service = MetricsService::new(store.clone());
    assert!(matches!(
        service
            .page(
                &caller(),
                true,
                &report.report_id,
                page_query(None),
                report.expires_at
            )
            .await,
        Err(MetricsError::Expired)
    ));
    store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn report_snapshot_refuses_invalidated_malformed_or_missing_parent() {
    let store = fixture().await;
    let report = ready(&store, 0, now()).await;
    store.verify_snapshot(&report).await.unwrap();
    let jobs = store.collection(JOBS);
    let filter = doc! {"_id":&report.report_id};
    let parent = jobs.find_one(filter.clone()).await.unwrap().unwrap();
    for invalid in [
        doc! {INVALIDATED_FIELD:true},
        doc! {"kind":"unknown"},
        doc! {"kind":null},
        doc! {"retire_after":"bad"},
        doc! {"retain_until":i64::MAX},
    ] {
        jobs.update_one(filter.clone(), doc! {"$set":invalid})
            .await
            .unwrap();
        assert!(matches!(
            store.verify_snapshot(&report).await,
            Err(MetricsError::Unavailable)
        ));
        jobs.replace_one(filter.clone(), parent.clone())
            .await
            .unwrap();
    }
    jobs.delete_one(filter).await.unwrap();
    assert!(matches!(
        store.verify_snapshot(&report).await,
        Err(MetricsError::NotFound)
    ));
    store.db.drop().await.unwrap();
}
