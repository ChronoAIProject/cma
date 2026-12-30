use super::queue::{ActivityQueue, ActivitySink};
use crate::shutdown::ShutdownCoordinator;
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityQuery, ActivityRecord, ActivityStore, Page, StoreError,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

#[derive(Default)]
struct Store {
    records: Mutex<Vec<ActivityRecord>>,
    batches: Mutex<Vec<Vec<ActivityRecord>>>,
    blocked: AtomicBool,
    release: Notify,
}

#[async_trait::async_trait]
impl ActivityStore for Store {
    async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
        panic!("queue must use batch port")
    }

    async fn append_many(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        self.batches.lock().unwrap().push(records.to_vec());
        if self.blocked.load(Ordering::Relaxed) {
            self.release.notified().await;
        }
        self.records.lock().unwrap().extend_from_slice(records);
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(self.records.lock().unwrap().clone(), None))
    }
}

fn record() -> ActivityRecord {
    ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
}

async fn wait_batches(store: &Store, count: usize) {
    for _ in 0..100 {
        if store.batches.lock().unwrap().len() >= count {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("worker did not begin expected batch");
}

#[tokio::test(start_paused = true)]
async fn coordinator_drains_partial_batches_without_waiting_for_batch_interval() {
    let store = Arc::new(Store::default());
    let (queue, worker) = ActivityQueue::new(store.clone());
    let records: Vec<_> = (0..513).map(|_| record()).collect();
    for record in &records {
        assert!(queue.try_enqueue(record.clone()));
    }
    let mut shutdown = ShutdownCoordinator::new();
    shutdown.push("fixture", worker.spawn(shutdown.subscribe()));
    let start = Instant::now();
    assert_eq!(shutdown.drain().await, 0);
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert_eq!(*store.records.lock().unwrap(), records);
    assert!(!queue.try_enqueue(record()));
}

#[tokio::test(start_paused = true)]
async fn coordinator_deadline_counts_all_outstanding_and_closes_admission() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = ::metrics::set_default_local_recorder(&recorder);
    let store = Arc::new(Store::default());
    store.blocked.store(true, Ordering::Relaxed);
    let (queue, worker) = ActivityQueue::new(store);
    for _ in 0..300 {
        assert!(queue.try_enqueue(record()));
    }
    let mut shutdown = ShutdownCoordinator::new();
    shutdown.push("fixture", worker.spawn(shutdown.subscribe()));
    let start = Instant::now();
    assert_eq!(shutdown.drain().await, 1);
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    let metrics = handle.render();
    assert!(
        metrics.contains("cma_activity_queue_records 0\n"),
        "{metrics}"
    );
    assert!(
        metrics.contains("cma_activity_queue_bytes 0\n"),
        "{metrics}"
    );
    assert!(handle
        .render()
        .contains("cma_activity_dropped_total{reason=\"shutdown\"} 300"));
    assert!(!queue.try_enqueue(record()));
}

#[tokio::test(start_paused = true)]
async fn shutdown_preserves_a_write_in_progress_and_drains_queued_tail() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = ::metrics::set_default_local_recorder(&recorder);
    let store = Arc::new(Store::default());
    store.blocked.store(true, Ordering::Relaxed);
    let (queue, worker) = ActivityQueue::new(store.clone());
    let mut shutdown = ShutdownCoordinator::new();
    shutdown.push("fixture", worker.spawn(shutdown.subscribe()));
    let records: Vec<_> = (0..300).map(|_| record()).collect();
    for record in &records {
        assert!(queue.try_enqueue(record.clone()));
    }
    wait_batches(&store, 1).await;
    shutdown.signal();
    tokio::task::yield_now().await;
    assert!(!queue.try_enqueue(record()));
    store.blocked.store(false, Ordering::Relaxed);
    store.release.notify_one();
    assert_eq!(shutdown.drain().await, 0);
    assert_eq!(*store.records.lock().unwrap(), records);
    assert_eq!(store.batches.lock().unwrap().len(), 2);
    let metrics = handle.render();
    assert!(
        metrics.contains("cma_activity_queue_records 0\n"),
        "{metrics}"
    );
}
