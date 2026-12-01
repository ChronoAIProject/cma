use super::*;
use crate::discord::status::{Outcome, Stage};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use tokio::{sync::mpsc, time::Instant};

struct Port {
    answer: Mutex<Result<&'static str, GatewayError>>,
    connected: AtomicUsize,
    closed: AtomicUsize,
    terminal: bool,
    revisions: mpsc::UnboundedSender<Instant>,
}

impl SourcePort for Port {
    fn replica_mode(&self) -> bool {
        true
    }

    fn revision<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, GatewayError>> {
        Box::pin(async {
            self.revisions.send(Instant::now()).unwrap();
            self.answer.lock().unwrap().map(str::to_owned)
        })
    }

    fn connect<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        mut stop: watch::Receiver<bool>,
        _: StatusAttempt,
    ) -> BoxFuture<'a, Attempt> {
        Box::pin(async move {
            self.connected.fetch_add(1, Ordering::SeqCst);
            let result = if self.terminal {
                Err(GatewayError::Authentication)
            } else {
                let _ = stop.changed().await;
                self.closed.fetch_add(1, Ordering::SeqCst);
                Ok(GatewayEnd {
                    transport_closed: true,
                    reason: EndReason::Stopped,
                    checkpoint: None,
                    retry_after: Duration::ZERO,
                })
            };
            Attempt {
                result,
                cooldown: Duration::ZERO,
            }
        })
    }
}

fn timing() -> Timing {
    Timing {
        poll: Duration::from_secs(1),
        retry: Duration::from_secs(1),
        resolution_retry: ResolutionRetryPolicy::BoundedAuthority,
        ..Timing::default()
    }
}

struct Fixture {
    port: Arc<Port>,
    revisions: mpsc::UnboundedReceiver<Instant>,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
    statuses: StatusRegistry,
}

impl Fixture {
    fn start(initial: Result<&'static str, GatewayError>, timing: Timing, terminal: bool) -> Self {
        let (revisions, received) = mpsc::unbounded_channel();
        let port = Arc::new(Port {
            answer: Mutex::new(initial),
            connected: AtomicUsize::new(0),
            closed: AtomicUsize::new(0),
            terminal,
            revisions,
        });
        let statuses = StatusRegistry::default();
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(run(
            port.clone(),
            "source".into(),
            stopped,
            timing,
            statuses.clone(),
        ));
        Self {
            port,
            revisions: received,
            stop,
            task,
            statuses,
        }
    }

    fn answer(&self, result: Result<&'static str, GatewayError>) {
        *self.port.answer.lock().unwrap() = result;
    }

    async fn next(&mut self, milliseconds: u64) -> Instant {
        tokio::time::timeout(Duration::from_millis(milliseconds), self.revisions.recv())
            .await
            .expect("revision did not arrive within its delay budget")
            .unwrap()
    }

    async fn finish(self, close_channel: bool) {
        let stopped_at = Instant::now();
        if close_channel {
            drop(self.stop);
        } else {
            self.stop.send(true).unwrap();
        }
        self.task.await.unwrap();
        assert_eq!(Instant::now(), stopped_at);
    }
}

#[tokio::test(start_paused = true)]
async fn preconnect_authority_refusal_defers_real_revision_calls() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let wall = time::OffsetDateTime::now_utc();
    let mut f = Fixture::start(Err(GatewayError::Authority), timing(), false);
    let mut last = f.next(1).await;
    for floor in [1000, 2000, 4000, 4000] {
        let view = f.statuses.view("source", None);
        assert_eq!(view.outcome, Outcome::Retrying);
        assert_eq!(view.last_failure_stage, Some(Stage::Resolve));
        assert_eq!(view.last_failure_code, Some(FailureCode::AuthorityRefused));
        assert_eq!(view.connected, Some(false));
        let retry_at = time::OffsetDateTime::parse(
            view.retry_at.as_deref().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        let current = time::OffsetDateTime::now_utc();
        let next = f.next(floor * 5 / 4 + 2).await;
        let waited = next - last;
        assert!(waited >= Duration::from_millis(floor));
        assert!(waited <= Duration::from_millis(floor * 5 / 4 + 1));
        // The status serializes wall time. The paused runtime proves the matching sleep.
        let earliest = wall + waited.saturating_sub(Duration::from_millis(2));
        assert!(retry_at >= earliest && retry_at <= current + waited);
        last = next;
    }
    assert_eq!(f.port.connected.load(Ordering::SeqCst), 0);
    let recorded = metrics.render();
    assert!(recorded.lines().any(|line| {
        line.starts_with("cmaeg_discord_source_revision_total{")
            && line.contains("phase=\"preconnect\"")
            && line.contains("result=\"authority\"")
            && line.ends_with(" 5")
    }));
    assert!(recorded.lines().any(|line| {
        line.starts_with("cmaeg_discord_source_resolution_retry_delay_seconds_count{")
            && line.contains("policy=\"bounded_authority\"")
            && line.ends_with(" 5")
    }));
    f.finish(false).await;
}

#[tokio::test(start_paused = true)]
async fn disabled_and_nonreplica_resolution_retries_keep_legacy_cadence() {
    for poll in [Duration::from_secs(1), Duration::from_secs(10)] {
        let mut f = Fixture::start(
            Err(GatewayError::Authority),
            Timing {
                poll,
                ..Timing::default()
            },
            false,
        );
        let mut last = f.next(1).await;
        for _ in 0..4 {
            let next = f.next(poll.as_millis() as u64 + 1).await;
            assert_eq!(next - last, poll);
            last = next;
        }
        assert_eq!(f.port.connected.load(Ordering::SeqCst), 0);
        f.finish(false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn resolution_recovery_resets_streak_and_active_revocation_keeps_original_poll() {
    let mut f = Fixture::start(Err(GatewayError::Authority), timing(), false);
    f.next(1).await;
    f.next(1252).await;
    f.next(2502).await;
    f.answer(Ok("revision"));
    let connected_at = f.next(5002).await;
    assert_eq!(f.port.connected.load(Ordering::SeqCst), 1);

    f.answer(Err(GatewayError::Authority));
    assert_eq!(f.next(1002).await - connected_at, timing().poll);
    let rejected_at = f.next(1).await;
    assert_eq!(f.port.closed.load(Ordering::SeqCst), 1);
    f.answer(Ok("revision"));
    let repaired_at = f.next(1252).await;
    assert!(repaired_at - rejected_at >= Duration::from_secs(1));
    assert_eq!(f.port.connected.load(Ordering::SeqCst), 2);
    f.finish(false).await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_and_watch_close_interrupt_resolution_backoff() {
    for close_channel in [false, true] {
        let mut f = Fixture::start(Err(GatewayError::Authority), timing(), false);
        f.next(1).await;
        f.next(1252).await;
        f.next(2502).await;
        assert_eq!(f.port.connected.load(Ordering::SeqCst), 0);
        f.finish(close_channel).await;
    }
}

#[tokio::test(start_paused = true)]
async fn resolution_backoff_preserves_terminal_history() {
    let mut f = Fixture::start(Ok("original"), timing(), true);
    f.next(1).await;
    assert_eq!(
        f.statuses.view("source", Some("original")).outcome,
        Outcome::Blocked
    );
    f.answer(Err(GatewayError::Authority));
    f.next(1002).await;
    assert_eq!(
        f.statuses.view("source", Some("original")).outcome,
        Outcome::Retrying
    );
    f.answer(Ok("original"));
    f.next(1252).await;
    let restored = f.statuses.view("source", Some("original"));
    assert_eq!(restored.outcome, Outcome::Blocked);
    assert_eq!(
        restored.last_failure_code,
        Some(FailureCode::AuthenticationFailed)
    );
    assert_eq!(restored.retry_at, None);
    assert_eq!(f.port.connected.load(Ordering::SeqCst), 1);
    f.answer(Ok("replacement"));
    f.next(1002).await;
    assert_eq!(f.port.connected.load(Ordering::SeqCst), 2);
    f.finish(false).await;
}
