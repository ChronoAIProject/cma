use super::*;
use crate::telemetry::names;
use futures_util::FutureExt;
use std::{future::Future, io::Write, sync::Mutex, time::Duration};

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn run(&self, future: impl Future<Output = ()>) {
        let writer = self.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        // Scope the subscriber over the runtime so spawned retries share this capture.
        // Every terminal test uses it, including tests that only assert metrics.
        tracing::subscriber::with_default(subscriber, || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap()
                .block_on(future);
        });
    }

    fn assert_drop(&self, reason: &str, cause: &str) {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        assert!(
            text.lines().any(|line| line.contains("WARN")
                && line.contains("turn failure could not reach delivery sink")
                && line.contains(&format!("reason=\"{reason}\""))
                && line.contains(&format!("cause=\"{cause}\""))),
            "{text}"
        );
    }
}

fn scheduler(
    measured: bool,
) -> (
    ShardedScheduler,
    crate::delivery::queue::Input<DeliveryCommand>,
) {
    if measured {
        ShardedScheduler::channel(1)
    } else {
        let (sender, receiver) = mpsc::channel(1);
        (ShardedScheduler::new(sender), receiver.into())
    }
}

fn fill(scheduler: &ShardedScheduler) {
    let (first, _) = reply("first", tracing::Span::none());
    scheduler.try_submit(first).unwrap();
}

fn drops(handle: &metrics_exporter_prometheus::PrometheusHandle, reason: &str, cause: &str) -> u64 {
    handle
        .render()
        .lines()
        .filter(|line| {
            line.starts_with(&format!("{}{{", names::DELIVERY_TERMINAL_DROPPED))
                && line.contains(&format!("reason=\"{reason}\""))
                && line.contains(&format!("cause=\"{cause}\""))
        })
        .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
        .sum()
}

async fn retries_finished(scheduler: &ShardedScheduler) {
    let permits = tokio::time::timeout(
        Duration::from_millis(1),
        scheduler
            .terminal_retries
            .acquire_many(MAX_TERMINAL_RETRIES as u32),
    )
    .await
    .expect("retry tasks did not release their slots")
    .unwrap();
    drop(permits);
}

fn turn() -> Arc<LaunchRequest> {
    let (DeliveryCommand::Reply { channel, event, .. }, _) =
        reply("fixture", tracing::Span::none())
    else {
        unreachable!()
    };
    let activity: cmaeg_core::activity::Activity = serde_json::from_str(include_str!(
        "../../../../cmaeg-core/tests/fixtures/activity.json"
    ))
    .unwrap();
    Arc::new(LaunchRequest {
        channel,
        idempotency_key: cmaeg_core::ids::IdempotencyKey::from_event(&activity.event_id),
        activity,
        conversation_id: event.conversation_id,
        event_ref: cmaeg_core::seal::EventRef::from_sealed("cmaeg1.ev.router-fixture".into()),
        received_at: std::time::Instant::now(),
        trace: tracing::Span::none(),
        timing: None,
        consumer: None,
    })
}

fn failure() -> TurnOutcome {
    TurnOutcome::Failed {
        code: "turn_timeout".into(),
        message: "provider turn exceeded its deadline".into(),
    }
}

#[test]
fn terminal_survives_transient_backpressure() {
    Logs::default().run(async {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        for measured in [false, true] {
            let (scheduler, mut queued) = scheduler(measured);
            fill(&scheduler);
            let turn = turn();
            scheduler.terminal(turn.clone(), failure());
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_millis(100)).await;
            assert!(matches!(
                queued.recv().await,
                Some(DeliveryCommand::Reply { .. })
            ));
            let delivered = tokio::time::timeout(Duration::from_secs(2), queued.recv())
                .await
                .expect("terminal notification was dropped while the queue was full")
                .unwrap();
            let DeliveryCommand::StreamOutcome {
                turn: delivered_turn,
                outcome,
                ..
            } = delivered
            else {
                panic!("expected the terminal failure notification")
            };
            assert!(Arc::ptr_eq(&turn, &delivered_turn));
            assert_eq!(outcome, failure());
            assert!(!handle.render().lines().any(|line| line
                .starts_with("cmaeg_delivery_terminal_dropped_total{")
                && !line.ends_with(" 0")));
            assert_eq!(
                scheduler.terminal_retries.available_permits(),
                MAX_TERMINAL_RETRIES
            );
            assert!(
                queued.recv().now_or_never().is_none(),
                "duplicate terminal notification"
            );
        }
    });
}

#[test]
fn terminal_releases_stalled_turns_at_the_deadline() {
    for measured in [false, true] {
        let logs = Logs::default();
        logs.run(async {
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let handle = recorder.handle();
            let _local = metrics::set_default_local_recorder(&recorder);
            let (scheduler, mut queued) = scheduler(measured);
            fill(&scheduler);
            let turn = turn();
            let retained = Arc::downgrade(&turn);
            scheduler.terminal(turn, failure());
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_millis(1999)).await;
            tokio::task::yield_now().await;
            assert!(retained.upgrade().is_some());
            assert_eq!(drops(&handle, "turn_timeout", "full"), 0);
            tokio::time::advance(Duration::from_millis(1)).await;
            tokio::task::yield_now().await;
            assert!(
                retained.upgrade().is_none(),
                "timed-out turn retained past two seconds"
            );
            assert_eq!(drops(&handle, "turn_timeout", "full"), 1);
            logs.assert_drop("turn_timeout", "full");
            assert_eq!(
                scheduler.terminal_retries.available_permits(),
                MAX_TERMINAL_RETRIES
            );
            assert!(matches!(
                queued.recv().await,
                Some(DeliveryCommand::Reply { .. })
            ));
            assert!(
                queued.recv().now_or_never().is_none(),
                "expired retry was delivered"
            );
        });
    }
}

#[test]
fn terminal_drops_closed_queues_immediately() {
    for measured in [false, true] {
        let logs = Logs::default();
        logs.run(async {
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let handle = recorder.handle();
            let _local = metrics::set_default_local_recorder(&recorder);
            let (scheduler, mut queued) = scheduler(measured);
            queued.close();
            let turn = turn();
            let retained = Arc::downgrade(&turn);
            let started = tokio::time::Instant::now();
            scheduler.terminal(turn, failure());
            assert!(retained.upgrade().is_none());
            assert_eq!(started.elapsed(), Duration::ZERO);
            assert_eq!(
                scheduler.terminal_retries.available_permits(),
                MAX_TERMINAL_RETRIES
            );
            assert_eq!(drops(&handle, "turn_timeout", "closed"), 1);
            logs.assert_drop("turn_timeout", "closed");
        });
    }
}

#[test]
fn terminal_detects_queue_closure_during_retry() {
    Logs::default().run(async {
        for measured in [false, true] {
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let handle = recorder.handle();
            let _local = metrics::set_default_local_recorder(&recorder);
            let (scheduler, mut queued) = scheduler(measured);
            fill(&scheduler);
            let turn = turn();
            let retained = Arc::downgrade(&turn);
            scheduler.terminal(turn, failure());
            tokio::task::yield_now().await;
            assert!(retained.upgrade().is_some());
            let started = tokio::time::Instant::now();
            queued.close();
            tokio::task::yield_now().await;
            assert!(retained.upgrade().is_none());
            assert_eq!(started.elapsed(), Duration::ZERO);
            assert_eq!(drops(&handle, "turn_timeout", "closed"), 1);
            assert_eq!(drops(&handle, "turn_timeout", "full"), 0);
            assert_eq!(
                scheduler.terminal_retries.available_permits(),
                MAX_TERMINAL_RETRIES
            );
        }
    });
}

#[test]
fn terminal_bounds_retry_tasks_and_reuses_released_slots() {
    for measured in [false, true] {
        let logs = Logs::default();
        logs.run(async {
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let handle = recorder.handle();
            let _local = metrics::set_default_local_recorder(&recorder);
            let (scheduler, mut queued) = scheduler(measured);
            fill(&scheduler);
            let mut retained = Vec::new();
            for _ in 0..MAX_TERMINAL_RETRIES {
                let turn = turn();
                retained.push(Arc::downgrade(&turn));
                scheduler.terminal(turn, failure());
            }
            let extra = turn();
            let rejected = Arc::downgrade(&extra);
            scheduler.terminal(extra, failure());
            assert!(rejected.upgrade().is_none());
            assert!(retained.iter().all(|turn| turn.upgrade().is_some()));
            assert_eq!(drops(&handle, "turn_timeout", "saturated"), 1);
            logs.assert_drop("turn_timeout", "saturated");
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_secs(2)).await;
            retries_finished(&scheduler).await;
            assert!(retained.iter().all(|turn| turn.upgrade().is_none()));
            assert_eq!(
                drops(&handle, "turn_timeout", "full"),
                MAX_TERMINAL_RETRIES as u64
            );
            assert_eq!(
                scheduler.terminal_retries.available_permits(),
                MAX_TERMINAL_RETRIES
            );
            scheduler.terminal(turn(), failure());
            assert_eq!(drops(&handle, "turn_timeout", "saturated"), 1);
            assert!(matches!(
                queued.recv().await,
                Some(DeliveryCommand::Reply { .. })
            ));
            let delivered = tokio::time::timeout(Duration::from_secs(1), queued.recv())
                .await
                .unwrap();
            assert!(matches!(
                delivered,
                Some(DeliveryCommand::StreamOutcome { .. })
            ));
        });
    }
}

#[test]
fn terminal_budget_starts_before_the_retry_task_is_polled() {
    Logs::default().run(async {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let (scheduler, mut queued) = scheduler(true);
        fill(&scheduler);
        let turn = turn();
        let retained = Arc::downgrade(&turn);
        scheduler.terminal(turn, failure());
        // Advance before the spawned task can start, then offer capacity at its deadline.
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(matches!(
            queued.recv().await,
            Some(DeliveryCommand::Reply { .. })
        ));
        tokio::task::yield_now().await;
        assert!(retained.upgrade().is_none());
        assert_eq!(drops(&handle, "turn_timeout", "full"), 1);
        assert!(queued.recv().now_or_never().is_none());
    });
}

#[test]
fn terminal_drop_labels_exclude_arbitrary_failure_details() {
    let logs = Logs::default();
    logs.run(async {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let (scheduler, queued) = scheduler(true);
        drop(queued);
        scheduler.terminal(
            turn(),
            TurnOutcome::Failed {
                code: "arbitrary-private-code".into(),
                message: "arbitrary-private-message".into(),
            },
        );
        assert_eq!(drops(&handle, "failed", "closed"), 1);
        logs.assert_drop("failed", "closed");
        assert!(!handle.render().contains("arbitrary-private"));
        assert!(!String::from_utf8(logs.0.lock().unwrap().clone())
            .unwrap()
            .contains("arbitrary-private"));
    });
}

#[test]
fn terminal_fast_path_does_not_need_a_retry_slot() {
    Logs::default().run(async {
        for measured in [false, true] {
            let (scheduler, mut queued) = scheduler(measured);
            let _slots = scheduler
                .terminal_retries
                .clone()
                .try_acquire_many_owned(MAX_TERMINAL_RETRIES as u32)
                .unwrap();
            scheduler.terminal(turn(), failure());
            assert!(matches!(
                queued.recv().now_or_never(),
                Some(Some(DeliveryCommand::StreamOutcome {
                    outcome: TurnOutcome::Failed { .. },
                    ..
                }))
            ));
        }
    });
}
