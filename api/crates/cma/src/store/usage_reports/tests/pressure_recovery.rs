use super::*;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn only_the_rejected_task_observes_pool_pressure() {
    let circuit = std::sync::atomic::AtomicU64::new(100);
    let (refused, hard_limit) = tokio::join!(
        track_report_pressure(async {
            tokio::task::yield_now().await;
            budget::check(&circuit, 99)
        }),
        track_report_pressure(async {
            tokio::task::yield_now().await;
            Err::<(), _>(MetricsError::Busy)
        })
    );
    assert!(matches!(refused, (Err(MetricsError::Busy), true)));
    assert!(matches!(hard_limit, (Err(MetricsError::Busy), false)));
    let recovered = track_report_pressure(async { budget::check(&circuit, 100) }).await;
    assert!(matches!(recovered, (Ok(()), false)));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pressure_defers_one_generation_without_publishing_partial_rows() {
    let store = retained_views::enabled().await;
    let others = ReportingStore::connect(
        &std::env::var("CHRONO_TEST_MONGODB_URI").unwrap(),
        store.db.name(),
        &[19; 32],
    )
    .await
    .unwrap()
    .with_view_policy((*store.view_policy).clone());
    seed(&store, &[state(0, now() - 3600)]).await;
    let selection = ViewInput::default().validate(now()).unwrap();
    for principal in [scope("unlisted", true), scope("operator", true)] {
        let pending = store
            .latest(&principal, &selection, now())
            .await
            .unwrap()
            .report;
        let id = &pending.report_id;
        let first = store
            .claim_report("report:0", "first")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&first.report.report_id, id);
        assert_eq!(first.generation, 1);
        let unpublished =
            crate::sandbox_metrics::generate_fixture_with_collection(store.clone(), &first, false)
                .await
                .unwrap();
        let filter = doc! {"report_id":id};
        assert_eq!(
            store
                .collection(ROWS)
                .count_documents(filter.clone())
                .await
                .unwrap(),
            1
        );
        let jobs = store.collection(JOBS);
        let job = || jobs.find_one(doc! {"_id":id});
        let reservation = job()
            .await
            .unwrap()
            .unwrap()
            .get_i64("reserved_bytes")
            .unwrap();
        store.circuit.store(now() + 30, Ordering::SeqCst);
        let rejected = track_report_pressure(store.snapshot()).await;
        assert!(matches!(rejected, (Err(MetricsError::Busy), true)));
        assert!(store.defer_for_pressure(&first).await.unwrap());
        assert!(!store.defer_for_pressure(&first).await.unwrap());
        assert!(store
            .finish_report(&first, unpublished, true)
            .await
            .is_err());
        assert_eq!(
            job()
                .await
                .unwrap()
                .unwrap()
                .get_i64("reserved_bytes")
                .unwrap(),
            reservation
        );
        assert!(others
            .claim_report("report:0", "early")
            .await
            .unwrap()
            .is_none());
        let interim = others.report(&principal, id, now()).await.unwrap();
        assert_eq!(interim.status, ReportStatus::Pending);
        assert!(interim.summary.is_none());
        assert!(others
            .report(&scope("stranger", true), id, now())
            .await
            .is_err());
        store
            .collection(JOBS)
            .update_one(doc! {"_id":id}, doc! {"$set":{"lease_until":0_i64}})
            .await
            .unwrap();
        let next = others
            .claim_report("report:0", "second")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&next.report.report_id, id);
        assert_eq!(next.generation, 2);
        assert_eq!(
            others
                .collection(ROWS)
                .count_documents(filter)
                .await
                .unwrap(),
            0
        );
        assert!(!others.defer_for_pressure(&next).await.unwrap());
        let report =
            crate::sandbox_metrics::generate_fixture_with_collection(others.clone(), &next, false)
                .await
                .unwrap();
        others.finish_report(&next, report, true).await.unwrap();
        let ready = others.report(&principal, id, now()).await.unwrap();
        assert_eq!(ready.status, ReportStatus::Ready);
        assert_eq!(ready.summary.unwrap().sandbox_count, 1);
        store.circuit.store(0, Ordering::SeqCst);
    }
    store.db.drop().await.unwrap();
}
