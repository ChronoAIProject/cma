use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use std::time::Duration;

use cma_sandbox_ops::{
    provenance_backfill::{run, ProvenanceBackfill, ProvenancePage},
    provenance_backfill_rules::*,
};
use layer2_core::{
    sandbox::store::{
        PageRequest, ProvenanceBackfillOutcome, ProvenanceBackfillProgress, SandboxStoreError,
    },
    AgentId,
};
use tokio::sync::{watch, Notify};

#[test]
fn provenance_durable_rule() {
    use BackfillAction::*;
    assert_eq!(
        provenance_durable(false, DurableProgress::Inactive),
        LegacyScan
    );
    assert_eq!(
        provenance_durable(true, DurableProgress::Inactive),
        LostActivation
    );
    for activated in [false, true] {
        assert_eq!(
            provenance_durable(activated, DurableProgress::Advanced),
            Durable { wait_seconds: 0 }
        );
        assert_eq!(
            provenance_durable(activated, DurableProgress::Busy),
            Durable { wait_seconds: 5 }
        );
        assert_eq!(
            provenance_durable(activated, DurableProgress::SweepFinished),
            Durable { wait_seconds: 300 }
        );
        assert_eq!(
            provenance_durable(activated, DurableProgress::Deferred),
            Deferred
        );
        assert_eq!(
            provenance_durable(activated, DurableProgress::Unavailable),
            Unavailable
        );
    }
}

#[test]
fn provenance_cursor_prefix_rule() {
    assert_eq!(provenance_cursor_prefix(b"ab", b"ac"), 1);
    assert_eq!(provenance_cursor_prefix(b"ab", b"abc"), 2);
    assert_eq!(provenance_cursor_prefix(b"ab", b"ab"), 2);
    assert_eq!(provenance_cursor_prefix(b"", b"ab"), 0);
}

#[test]
fn provenance_cursor_order_rule() {
    for (previous, next, expected) in [
        ("a", "b", true),
        ("a", "a", false),
        ("b", "a", false),
        ("a", "aa", true),
        ("aa", "a", false),
        ("", "", false),
        ("é", "中", true),
        ("éa", "éb", true),
        ("x", "", false),
    ] {
        assert_eq!(
            provenance_cursor_advances(previous.as_bytes(), next.as_bytes()),
            expected
        );
    }
}

#[test]
fn provenance_page_rule() {
    use CursorAction::*;
    assert_eq!(provenance_page(None, Some(b"a"), Some(b"a")), Advance);
    assert_eq!(provenance_page(Some(b"a"), Some(b"b"), Some(b"b")), Advance);
    assert_eq!(provenance_page(Some(b"a"), Some(b"a"), Some(b"a")), Retry);
    assert_eq!(provenance_page(Some(b"b"), Some(b"a"), Some(b"a")), Retry);
    assert_eq!(provenance_page(None, Some(b"b"), Some(b"a")), Retry);
    assert_eq!(provenance_page(None, Some(b"a"), None), Retry);
    assert_eq!(provenance_page(Some(b"a"), None, Some(b"a")), Restart);
}

#[test]
fn provenance_item_rule() {
    assert_eq!(provenance_item(Ok(None)), None);
    assert_eq!(provenance_item(Ok(Some(true))), Some((1, 0)));
    assert_eq!(provenance_item(Ok(Some(false))), Some((0, 0)));
    assert_eq!(provenance_item(Err(())), Some((0, 1)));
}

#[derive(Default)]
struct RecordingBackfill {
    index: AtomicUsize,
    times: Mutex<Vec<tokio::time::Instant>>,
    finished: Notify,
}

#[async_trait::async_trait]
impl ProvenanceBackfill for RecordingBackfill {
    async fn durable(
        &self,
        worker: &str,
    ) -> Result<Option<Option<ProvenanceBackfillProgress>>, SandboxStoreError> {
        assert_eq!(worker, "fixture");
        self.times.lock().unwrap().push(tokio::time::Instant::now());
        match self.index.fetch_add(1, Ordering::SeqCst) {
            0 => Err(SandboxStoreError::Unavailable("fixture".into())),
            1 => Ok(None),
            2 => Ok(Some(Some(ProvenanceBackfillProgress::Busy))),
            3 => Ok(Some(Some(ProvenanceBackfillProgress::Advanced))),
            4 => Ok(Some(None)),
            5 => Ok(Some(Some(ProvenanceBackfillProgress::SweepFinished))),
            _ => {
                self.finished.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn scan(&self, _: &PageRequest) -> Result<Option<ProvenancePage>, SandboxStoreError> {
        panic!("activated or unresolved durable progress cannot enter the legacy scan");
    }

    async fn capture(
        &self,
        _: &AgentId,
    ) -> Result<Option<ProvenanceBackfillOutcome>, SandboxStoreError> {
        panic!("legacy capture is unavailable");
    }
}

#[tokio::test(start_paused = true)]
async fn activation_never_falls_back_to_legacy_scan() {
    let port = RecordingBackfill::default();
    let (_sender, receiver) = watch::channel(false);
    let runner = run(&port, "fixture", &receiver);
    tokio::pin!(runner);
    tokio::select! {
        _ = &mut runner => panic!("worker ended prematurely"),
        _ = port.finished.notified() => (),
    }
    let times = port.times.lock().unwrap();
    let offsets: Vec<_> = times.iter().map(|t| (*t - times[0]).as_secs()).collect();
    assert_eq!(offsets, [0, 0, 0, 5, 5, 10, 310]);
    assert_eq!(times[6] - times[5], Duration::from_secs(300));
}

#[tokio::test(start_paused = true)]
async fn worker_launch_keeps_startup_clear_and_cancels_io() {
    use cma_sandbox_ops::provenance_backfill_worker::spawn;
    use tokio::time::{advance, Instant};

    struct PendingCapture(tokio::sync::oneshot::Sender<()>);

    #[async_trait::async_trait]
    impl ProvenanceBackfill for PendingCapture {
        async fn durable(
            &self,
            worker: &str,
        ) -> Result<Option<Option<ProvenanceBackfillProgress>>, SandboxStoreError> {
            assert_eq!(worker, "worker-identity");
            let _retained = &self.0;
            std::future::pending::<()>().await;
            unreachable!("the shutdown branch should drop the in-flight read")
        }

        async fn scan(&self, _: &PageRequest) -> Result<Option<ProvenancePage>, SandboxStoreError> {
            panic!("the durable read has not completed")
        }

        async fn capture(
            &self,
            _: &AgentId,
        ) -> Result<Option<ProvenanceBackfillOutcome>, SandboxStoreError> {
            panic!("the durable read has not completed")
        }
    }

    let start = Instant::now();
    let (stop, shutdown) = watch::channel(false);
    let (started_tx, mut started) = tokio::sync::oneshot::channel();
    let (drop_signal, dropped) = tokio::sync::oneshot::channel();
    let handle = spawn(shutdown, move |timing| {
        assert_eq!(timing.io_timeout_seconds, 15);
        assert_eq!(timing.scan_delay_millis, 0);
        assert_eq!(timing.item_delay_millis, 250);
        started_tx.send(Instant::now()).unwrap();
        (PendingCapture(drop_signal), "worker-identity".into())
    });
    tokio::task::yield_now().await;
    advance(Duration::from_secs(29)).await;
    assert!(matches!(
        started.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    advance(Duration::from_secs(1)).await;
    assert_eq!(started.await.unwrap() - start, Duration::from_secs(30));
    stop.send(true).unwrap();
    handle.await.unwrap();
    assert!(dropped.await.is_err());

    let (cancel, shutdown) = watch::channel(false);
    let handle = spawn::<PendingCapture>(shutdown, |_| {
        panic!("shutdown must win before opening the port")
    });
    cancel.send(true).unwrap();
    handle.await.unwrap();
}
