use cma_sandbox_ops::sandbox::reconciliation_pending_homes::{
    PendingHomesPage, PendingHomesSchedule, PendingHomesSweep,
};
use layer2_core::StoreError;
use mongodb::bson::{doc, Document};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime},
};

#[derive(Default)]
struct Sweep(AtomicUsize);

#[async_trait::async_trait]
impl PendingHomesSweep<Document> for Sweep {
    type Error = StoreError;

    async fn sweep_pending_homes(
        &self,
        _: Option<Document>,
        _: &Mutex<Option<Document>>,
    ) -> Result<PendingHomesPage<Document>, Self::Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(StoreError::Unavailable("unreadable capacity state".into()))
    }
}

#[tokio::test]
async fn pending_home_failures_are_reported_and_throttled_on_each_replica() {
    let sweep = Sweep::default();
    let mut first = PendingHomesSchedule::default();
    let mut second = PendingHomesSchedule::default();
    for seconds in [0, 1, 299, 300] {
        first
            .run(
                &sweep,
                SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
            )
            .await;
    }
    second.run(&sweep, SystemTime::UNIX_EPOCH).await;
    assert_eq!(sweep.0.load(Ordering::Relaxed), 3);
    first
        .run(&sweep, SystemTime::UNIX_EPOCH + Duration::from_secs(299))
        .await;
    assert_eq!(sweep.0.load(Ordering::Relaxed), 4);
}

#[derive(Default)]
struct Slow(Mutex<Vec<Option<Document>>>);

#[async_trait::async_trait]
impl PendingHomesSweep<Document> for Slow {
    type Error = StoreError;

    async fn sweep_pending_homes(
        &self,
        after: Option<Document>,
        progress: &Mutex<Option<Document>>,
    ) -> Result<PendingHomesPage<Document>, Self::Error> {
        self.0.lock().unwrap().push(after.clone());
        if let Some(after) = after {
            assert_eq!(after.get_str("launch").unwrap(), "slow-prefix");
            Ok(PendingHomesPage {
                scanned: 1,
                released: 1,
                ..Default::default()
            })
        } else {
            *progress.lock().unwrap() =
                Some(doc! {"scope":"launch_home_capacity","launch":"slow-prefix"});
            std::future::pending().await
        }
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_retains_candidate_progress_and_a_later_page_can_repair() {
    let sweep = Slow::default();
    let mut schedule = PendingHomesSchedule::default();
    let started = tokio::time::Instant::now();
    let coarse = SystemTime::UNIX_EPOCH;
    schedule.run(&sweep, coarse).await;
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert_eq!(sweep.0.lock().unwrap().as_slice(), &[None]);
    schedule
        .run(&sweep, coarse + Duration::from_secs(299))
        .await;
    assert_eq!(sweep.0.lock().unwrap().as_slice(), &[None]);
    schedule
        .run(&sweep, coarse + Duration::from_secs(300))
        .await;
    schedule
        .run(&sweep, coarse + Duration::from_secs(600))
        .await;
    assert_eq!(
        sweep.0.lock().unwrap().as_slice(),
        &[
            None,
            Some(doc! {"scope":"launch_home_capacity","launch":"slow-prefix"}),
            None,
        ]
    );
}
