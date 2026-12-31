use cma_sandbox_ops::title_schedule_rules::*;

#[test]
fn title_schedule_gates() {
    assert!(title_discovery_allowed(false, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 4, 4));
    assert!(!title_discovery_allowed(false, false, 3, 4));
    assert!(!title_discovery_allowed(true, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 0, 0));

    assert!(title_start_allowed(3, 4, true));
    assert!(!title_start_allowed(3, 4, false));
    assert!(!title_start_allowed(4, 4, true));

    assert_eq!(title_queue_prefix(0), 0);
    assert_eq!(title_queue_prefix(19), 19);
    assert_eq!(title_queue_prefix(20), 20);
    assert_eq!(title_queue_prefix(21), 20);
    assert_eq!(title_queue_prefix(usize::MAX), 20);
}

#[test]
fn title_queue_keeps_original_order_and_duplicates_inside_the_prefix() {
    let mut rows = ["held"; 21];
    rows[3] = "a";
    rows[5] = "b";
    rows[19] = "a";
    rows[20] = "outside";
    assert_eq!(title_queue_indices(&rows, &["held"]), vec![3, 5, 19]);
    assert!(title_queue_indices(&[], &[]).is_empty());
    assert_eq!(title_queue_indices(&["a"], &[]), vec![0]);
    assert!(title_queue_indices(&["held"], &["held"]).is_empty());
}

#[test]
fn title_failure_labels_are_stable_and_content_free() {
    assert_eq!(
        title_failure_label(TitleFailure::InvalidHolder),
        "title work failed: invalid holder"
    );
    assert_eq!(
        title_failure_label(TitleFailure::InconsistentEvidence),
        "title work failed: inconsistent evidence"
    );
    assert_eq!(
        title_failure_label(TitleFailure::GenerationUnavailable),
        "title work failed: generation unavailable"
    );
    assert_eq!(
        title_failure_label(TitleFailure::EffectUnknown),
        "title work failed: provider effect unresolved"
    );
    assert_eq!(
        title_failure_label(TitleFailure::Budget),
        "title work failed: budget refused"
    );
    assert_eq!(
        title_failure_label(TitleFailure::Store),
        "title work failed: store unavailable"
    );
}

mod scheduler {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use cma_sandbox_ops::title_scheduler::{AgentTitleScheduler, TitleScheduleWork};
    use layer2_core::budget::BudgetError;
    use layer2_core::diagnostic_context::DiagnosticContext;
    use layer2_core::sandbox::store::{Page, PageRequest};
    use layer2_core::sandbox::{AgentTitleOutcome, AgentTitleServiceError, AgentTitleStoreError};
    use layer2_core::AgentId;
    use tokio::sync::{mpsc, oneshot, watch};
    use tokio::time::{timeout, Instant};

    type TitleResult = Result<AgentTitleOutcome, AgentTitleServiceError>;

    enum Event {
        Discover(PageRequest, oneshot::Sender<Page<AgentId>>),
        Start(AgentId, Instant, oneshot::Sender<TitleResult>),
    }

    struct RecordingWork(mpsc::UnboundedSender<Event>);

    #[async_trait::async_trait]
    impl TitleScheduleWork for RecordingWork {
        async fn candidates(
            &self,
            page: &PageRequest,
        ) -> Result<Page<AgentId>, AgentTitleServiceError> {
            let (reply, result) = oneshot::channel();
            assert!(self.0.send(Event::Discover(page.clone(), reply)).is_ok());
            Ok(result.await.expect("recorded discovery reply"))
        }

        async fn run_one(self: Arc<Self>, id: &AgentId) -> TitleResult {
            let (reply, result) = oneshot::channel();
            assert!(self
                .0
                .send(Event::Start(id.clone(), Instant::now(), reply))
                .is_ok());
            result.await.expect("recorded title reply")
        }
    }

    struct DiagnosticWork(mpsc::UnboundedSender<DiagnosticContext>);

    #[async_trait::async_trait]
    impl TitleScheduleWork for DiagnosticWork {
        async fn candidates(
            &self,
            page: &PageRequest,
        ) -> Result<Page<AgentId>, AgentTitleServiceError> {
            assert_eq!(page.cursor, None);
            self.0.send(DiagnosticContext::current()).unwrap();
            Ok(Page {
                items: vec![AgentId("first".into())],
                next: None,
            })
        }

        async fn run_one(self: Arc<Self>, id: &AgentId) -> TitleResult {
            assert_eq!(id.as_str(), "first");
            self.0.send(DiagnosticContext::current()).unwrap();
            Ok(AgentTitleOutcome::Generated)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_preserves_discovery_and_execution_contexts() {
        let (send, mut observations) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let task = AgentTitleScheduler::new(Arc::new(DiagnosticWork(send))).spawn(shutdown);
        for phase in ["discovery", "execution"] {
            let context = timeout(Duration::from_secs(4), observations.recv())
                .await
                .expect("diagnostic context before the next poll")
                .expect("scheduler observation");
            assert_eq!((context.worker, context.phase), ("title_scheduler", phase));
        }
        stop.send(true).unwrap();
        task.await.unwrap();
    }

    async fn event(events: &mut mpsc::UnboundedReceiver<Event>) -> Event {
        timeout(Duration::from_secs(12), events.recv())
            .await
            .expect("scheduler event before the test deadline")
            .expect("scheduler port is still open")
    }

    async fn page_reply(
        events: &mut mpsc::UnboundedReceiver<Event>,
        cursor: Option<&str>,
    ) -> oneshot::Sender<Page<AgentId>> {
        let Event::Discover(request, reply) = event(events).await else {
            panic!("expected discovery");
        };
        assert_eq!(request.limit, 20);
        assert_eq!(request.cursor.as_deref(), cursor);
        reply
    }

    fn send_page(reply: oneshot::Sender<Page<AgentId>>, ids: &[&str], next: Option<&str>) {
        assert!(reply
            .send(Page {
                items: ids.iter().map(|id| AgentId((*id).into())).collect(),
                next: next.map(str::to_owned),
            })
            .is_ok());
    }

    async fn started(
        events: &mut mpsc::UnboundedReceiver<Event>,
        expected: &str,
    ) -> (Instant, oneshot::Sender<TitleResult>) {
        let Event::Start(id, at, reply) = event(events).await else {
            panic!("expected title start");
        };
        assert_eq!(id.as_str(), expected);
        (at, reply)
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_serializes_discovery_and_drains_only_started_titles() {
        let (record, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let mut task = AgentTitleScheduler::new(Arc::new(RecordingWork(record))).spawn(shutdown);

        let reply = page_reply(&mut events, None).await;
        assert!(timeout(Duration::from_secs(4), events.recv())
            .await
            .is_err());
        send_page(reply, &["first", "queued"], None);
        let (_, running) = started(&mut events, "first").await;

        stop.send(true).unwrap();
        assert!(timeout(Duration::from_secs(2), &mut task).await.is_err());
        timeout(Duration::from_secs(2), &mut task)
            .await
            .unwrap()
            .unwrap();
        assert!(running.send(Ok(AgentTitleOutcome::Generated)).is_err());
        assert!(matches!(
            events.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_drains_started_titles_when_shutdown_sender_closes() {
        let (record, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let mut task = AgentTitleScheduler::new(Arc::new(RecordingWork(record))).spawn(shutdown);

        let reply = page_reply(&mut events, None).await;
        stop.send(false).unwrap();
        send_page(reply, &["first", "queued"], None);
        let (_, running) = started(&mut events, "first").await;

        drop(stop);
        assert!(timeout(Duration::from_secs(1), &mut task).await.is_err());
        running.send(Ok(AgentTitleOutcome::Generated)).unwrap();
        timeout(Duration::from_secs(1), &mut task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            events.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_observes_initial_stop_before_discovery() {
        let (record, mut events) = mpsc::unbounded_channel();
        let (_stop, shutdown) = watch::channel(true);
        let task = AgentTitleScheduler::new(Arc::new(RecordingWork(record))).spawn(shutdown);

        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            events.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_keeps_page_order_cursor_and_dispatch_interval() {
        let (record, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let task = AgentTitleScheduler::new(Arc::new(RecordingWork(record))).spawn(shutdown);

        send_page(
            page_reply(&mut events, None).await,
            &["held"],
            Some("first-cursor"),
        );
        let (held_at, held) = started(&mut events, "held").await;

        let mut rows = ["held"; 21];
        rows[3] = "early";
        rows[5] = "middle";
        rows[19] = "early";
        rows[20] = "outside";
        let next = page_reply(&mut events, Some("first-cursor")).await;
        send_page(next, &rows, Some("raw-cursor"));

        let (first_at, first) = started(&mut events, "early").await;
        assert!(first_at.duration_since(held_at) >= Duration::from_secs(10));
        first.send(Ok(AgentTitleOutcome::Generated)).unwrap();

        let (second_at, second) = started(&mut events, "middle").await;
        assert!(second_at.duration_since(first_at) >= Duration::from_secs(10));
        second.send(Ok(AgentTitleOutcome::Generated)).unwrap();

        let (third_at, third) = started(&mut events, "early").await;
        assert!(third_at.duration_since(second_at) >= Duration::from_secs(10));
        third.send(Ok(AgentTitleOutcome::Generated)).unwrap();
        held.send(Ok(AgentTitleOutcome::Generated)).unwrap();

        send_page(page_reply(&mut events, Some("raw-cursor")).await, &[], None);
        stop.send(true).unwrap();
        task.await.unwrap();
    }

    #[derive(Clone, Default)]
    struct DeferralLog(Arc<Mutex<Vec<u8>>>);

    impl Write for DeferralLog {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scheduler_logs_the_exact_redacted_refusal_reason() {
        let cases = [
            (
                AgentTitleServiceError::InvalidHolder,
                "title work failed: invalid holder",
            ),
            (
                AgentTitleServiceError::InconsistentEvidence,
                "title work failed: inconsistent evidence",
            ),
            (
                AgentTitleServiceError::GenerationUnavailable,
                "title work failed: generation unavailable",
            ),
            (
                AgentTitleServiceError::EffectUnknown,
                "title work failed: provider effect unresolved",
            ),
            (
                AgentTitleServiceError::Budget(BudgetError::OwnerExhausted),
                "title work failed: budget refused",
            ),
            (
                AgentTitleServiceError::Store(AgentTitleStoreError::Corrupt),
                "title work failed: store unavailable",
            ),
        ];

        for (failure, expected) in cases {
            let log = DeferralLog::default();
            let writer = log.clone();
            let subscriber = tracing_subscriber::fmt()
                .json()
                .without_time()
                .with_writer(move || writer.clone())
                .finish();
            let _subscriber = tracing::subscriber::set_default(subscriber);
            let (record, mut events) = mpsc::unbounded_channel();
            let (stop, shutdown) = watch::channel(false);
            let task = AgentTitleScheduler::new(Arc::new(RecordingWork(record))).spawn(shutdown);

            send_page(page_reply(&mut events, None).await, &["agent"], None);
            let (_, running) = started(&mut events, "agent").await;
            running.send(Err(failure)).unwrap();
            stop.send(true).unwrap();
            task.await.unwrap();

            let record: serde_json::Value = serde_json::from_slice(&log.0.lock().unwrap()).unwrap();
            assert_eq!(record["fields"]["message"], "agent title task deferred");
            assert_eq!(record["fields"]["reason"], expected);
            assert_eq!(record["fields"].as_object().unwrap().len(), 2);
        }
    }
}
