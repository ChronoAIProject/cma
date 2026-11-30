use super::*;
use crate::{
    ingress::routing_store::RecoveryIssue,
    replicas::diagnostics::{ScanError, Stage},
};
use std::sync::atomic::AtomicBool;
use tokio::{sync::Notify, time::Instant};

struct ScriptedSource {
    pages: Mutex<VecDeque<PageResult>>,
    cursors: Mutex<Vec<Option<String>>>,
    pending_repair: AtomicBool,
    scans: mpsc::UnboundedSender<Instant>,
}

impl ScriptedSource {
    fn new(
        pages: impl IntoIterator<Item = PageResult>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Instant>) {
        let (scans, rx) = mpsc::unbounded_channel();
        let source = Arc::new(Self {
            pages: Mutex::new(pages.into_iter().collect()),
            cursors: Mutex::new(Vec::new()),
            pending_repair: AtomicBool::new(false),
            scans,
        });
        (source, rx)
    }
}

impl RecoverySource for ScriptedSource {
    fn has_pending_repair(&self) -> bool {
        self.pending_repair.load(Ordering::Acquire)
    }

    fn page<'a>(&'a self, after: Option<&'a str>) -> BoxFuture<'a, PageResult> {
        Box::pin(async move {
            self.cursors.lock().unwrap().push(after.map(str::to_owned));
            let _ = self.scans.send(Instant::now());
            self.pages
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Ok(page(Vec::new(), None)))
        })
    }
}

fn backoff_config() -> ScheduleConfig {
    ScheduleConfig {
        concurrency: 1,
        queue_capacity: 8,
        page_delay: Duration::from_millis(25),
        sweep_delay: Duration::from_millis(100),
        drain_timeout: Duration::from_millis(100),
    }
}

async fn next_scan(rx: &mut mpsc::UnboundedReceiver<Instant>) -> Instant {
    rx.recv().await.expect("expected scheduled scan")
}

fn sample_plan() -> AdmittedPlan {
    std::thread::spawn(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async { setup().await.plan })
    })
    .join()
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn empty_sweeps_back_off_to_idle_max_and_never_stall() {
    let (source, mut scans) = ScriptedSource::new([]);
    let (executor, _started) = make_executor(10, false);
    let (scheduler, _handle) = Scheduler::new(source, executor, backoff_config()).unwrap();
    let scheduler = scheduler.with_idle_sweep_max(Duration::from_secs(1));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(stopped));

    let mut times = Vec::new();
    for _ in 0..7 {
        times.push(next_scan(&mut scans).await);
    }
    let deltas: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(
        deltas,
        vec![
            Duration::from_millis(100),
            Duration::from_millis(200),
            Duration::from_millis(400),
            Duration::from_millis(800),
            Duration::from_secs(1),
            Duration::from_secs(1),
        ]
    );

    stop.send(true).unwrap();
    let report = task.await.unwrap();
    assert!(!report.recovery_failed);
}

#[tokio::test(start_paused = true)]
async fn wake_notifies_immediately_and_resets_backoff_to_sweep_delay() {
    let (source, mut scans) = ScriptedSource::new([]);
    let (executor, _started) = make_executor(10, false);
    let wake = Arc::new(Notify::new());
    let (scheduler, _handle) = Scheduler::new(source, executor, backoff_config()).unwrap();
    let scheduler = scheduler
        .with_idle_sweep_max(Duration::from_secs(1))
        .with_wake(Arc::clone(&wake));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(stopped));

    let mut last = next_scan(&mut scans).await;
    for expected in [100, 200, 400, 800, 1000] {
        let now = next_scan(&mut scans).await;
        assert_eq!(now - last, Duration::from_millis(expected));
        last = now;
    }

    // Advance only 50ms into the next 1000ms idle sleep and wake locally.
    tokio::time::advance(Duration::from_millis(50)).await;
    tokio::task::yield_now().await;
    assert!(scans.try_recv().is_err());

    wake.notify_one();
    let woken = next_scan(&mut scans).await;
    assert_eq!(woken - last, Duration::from_millis(50));

    // Backoff must reset to sweep_delay (100ms) and double cleanly again.
    let after_reset = next_scan(&mut scans).await;
    assert_eq!(after_reset - woken, Duration::from_millis(100));
    let doubled = next_scan(&mut scans).await;
    assert_eq!(doubled - after_reset, Duration::from_millis(200));

    stop.send(true).unwrap();
    assert!(!task.await.unwrap().recovery_failed);
}

#[tokio::test(start_paused = true)]
async fn does_not_back_off_for_cursor_pending_repair_work_issues_or_errors() {
    let mut plan = sample_plan();
    plan.targets.truncate(1);

    let (source, mut scans) = ScriptedSource::new([
        Ok(page(Vec::new(), Some("p1"))),
        Ok(page(Vec::new(), None)),
        Ok(page(Vec::new(), None)),
        Ok(page(vec![plan], None)),
        Ok(RecoveryPage {
            plans: Vec::new(),
            issues: vec![RecoveryIssue {
                record_id: "bad-record".into(),
                error: AdmissionError::Unavailable,
                diagnostic: None,
            }],
            next_cursor: None,
        }),
        Err(ScanError::new(
            AdmissionError::Unavailable,
            Stage::AdmissionScan,
            None,
        )),
    ]);
    source.pending_repair.store(true, Ordering::Release);

    let (executor, _started) = make_executor(10, false);
    let (scheduler, _handle) = Scheduler::new(source.clone(), executor, backoff_config()).unwrap();
    let scheduler = scheduler.with_idle_sweep_max(Duration::from_secs(1));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(stopped));

    // Scan 1: next_cursor = Some("p1") -> sleeps page_delay (25ms).
    let t0 = next_scan(&mut scans).await;
    // Scan 2: empty, next_cursor = None, pending_repair = true -> sleeps sweep_delay (100ms).
    let t1 = next_scan(&mut scans).await;
    assert_eq!(t1 - t0, Duration::from_millis(25));

    // Scan 3: still pending_repair = true -> must stay at 100ms (no backoff).
    let t2 = next_scan(&mut scans).await;
    assert_eq!(t2 - t1, Duration::from_millis(100));
    source.pending_repair.store(false, Ordering::Release);

    // Scan 4: non-empty plans -> sleeps sweep_delay (100ms).
    let t3 = next_scan(&mut scans).await;
    assert_eq!(t3 - t2, Duration::from_millis(100));

    // Scan 5: non-empty issues -> sleeps sweep_delay (100ms).
    let t4 = next_scan(&mut scans).await;
    assert_eq!(t4 - t3, Duration::from_millis(100));

    // Scan 6: Err(_) -> sleeps sweep_delay (100ms).
    let t5 = next_scan(&mut scans).await;
    assert_eq!(t5 - t4, Duration::from_millis(100));

    // Scan 7: first truly empty page -> sleeps 100ms, then backs off to 200ms.
    let t6 = next_scan(&mut scans).await;
    assert_eq!(t6 - t5, Duration::from_millis(100));
    let t7 = next_scan(&mut scans).await;
    assert_eq!(t7 - t6, Duration::from_millis(100));
    let t8 = next_scan(&mut scans).await;
    assert_eq!(t8 - t7, Duration::from_millis(200));

    assert_eq!(
        &source.cursors.lock().unwrap()[..3],
        &[None, Some("p1".into()), None]
    );

    stop.send(true).unwrap();
    assert!(!task.await.unwrap().recovery_failed);
}

#[tokio::test(start_paused = true)]
async fn full_handle_notify_wakes_scan_immediately_while_complete_notify_does_not() {
    let mut one_target = sample_plan();
    assert!(one_target.targets.len() >= 2);
    let multi_target = one_target.clone();
    one_target.targets.truncate(1);

    let (source, mut scans) = ScriptedSource::new([]);
    let (executor, mut started) = make_executor(0, false);
    let wake = Arc::new(Notify::new());
    let (scheduler, handle) = Scheduler::new(
        source,
        executor.clone(),
        ScheduleConfig {
            concurrency: 1,
            queue_capacity: 1,
            ..backoff_config()
        },
    )
    .unwrap();
    let scheduler = scheduler
        .with_idle_sweep_max(Duration::from_secs(1))
        .with_wake(wake);
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(stopped));

    // Back off to 1000ms idle sweep.
    let mut last = next_scan(&mut scans).await;
    for expected in [100, 200, 400, 800, 1000] {
        let now = next_scan(&mut scans).await;
        assert_eq!(now - last, Duration::from_millis(expected));
        last = now;
    }

    // Complete enqueue fits in sender without waking scan spuriously.
    tokio::time::advance(Duration::from_millis(50)).await;
    assert!(handle.notify(&one_target));
    assert_eq!(started.recv().await.unwrap(), one_target.targets[0].id);
    tokio::task::yield_now().await;
    assert!(
        scans.try_recv().is_err(),
        "complete notify must not spuriously wake idle scan"
    );

    // Worker slot is now busy (0 permits) and queue_capacity is 1: sending
    // multi_target overflows the bounded queue (complete == false) and MUST wake scan.
    assert!(!handle.notify(&multi_target));
    let woken = next_scan(&mut scans).await;
    assert_eq!(woken - last, Duration::from_millis(50));

    // Next empty sweep reflects reset backoff (100ms).
    let after_reset = next_scan(&mut scans).await;
    assert_eq!(after_reset - woken, Duration::from_millis(100));

    stop.send(true).unwrap();
    executor.permits.add_permits(10);
    let report = task.await.unwrap();
    assert!(!report.recovery_failed);
    assert_eq!(report.aborted, 0);
}
