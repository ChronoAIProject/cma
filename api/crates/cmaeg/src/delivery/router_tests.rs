use super::*;
use crate::delivery::intents::{DeliveryOutcome, ReplySource};
use crate::telemetry::names;
use cmaeg_core::{
    channel::ChannelDefinition,
    ids::ChannelId,
    message::{OutboundMessage, RenderingOutcome, RenderingReport},
    seal::{ChannelPointer, EventRefPayload, ReplyAddress},
};
use futures_util::FutureExt;
use std::{io::Write, sync::Mutex, time::Duration};
use tokio::sync::oneshot;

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
    fn capture(&self) -> tracing::subscriber::DefaultGuard {
        let writer = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish(),
        )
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
    super::super::queue::Input<DeliveryCommand>,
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
        "../../../cmaeg-core/tests/fixtures/activity.json"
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

#[tokio::test(start_paused = true)]
async fn terminal_survives_transient_backpressure() {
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
}

#[tokio::test(start_paused = true)]
async fn terminal_releases_stalled_turns_at_the_deadline() {
    for measured in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let logs = Logs::default();
        let _traced = logs.capture();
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
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_drops_closed_queues_immediately() {
    for measured in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let logs = Logs::default();
        let _traced = logs.capture();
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
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_detects_queue_closure_during_retry() {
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
}

#[tokio::test(start_paused = true)]
async fn terminal_bounds_retry_tasks_and_reuses_released_slots() {
    for measured in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let logs = Logs::default();
        let _traced = logs.capture();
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
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_budget_starts_before_the_retry_task_is_polled() {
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
}

#[tokio::test]
async fn terminal_drop_labels_exclude_arbitrary_failure_details() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _local = metrics::set_default_local_recorder(&recorder);
    let logs = Logs::default();
    let _traced = logs.capture();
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
}

#[tokio::test(start_paused = true)]
async fn terminal_fast_path_does_not_need_a_retry_slot() {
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
}

fn reply(text: &str, trace: tracing::Span) -> (DeliveryCommand, oneshot::Receiver<IntentReceipt>) {
    let definition: ChannelDefinition = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    let channel = crate::channels::resolver::ResolvedChannel {
        id: ChannelId::new("cmaeg1.ch.router-fixture").unwrap(),
        pointer: ChannelPointer {
            v: 1,
            record_id: definition.record_id.clone(),
            record_url: "https://cma.example/api/v1/gateway/channel-records/record-1".into(),
        },
        definition,
        agent_key_hash: [0; 32],
        consumer_keys: Vec::new(),
        loaded_at: std::time::Instant::now(),
        version: 1,
    };
    let event = EventRefPayload {
        telegram_admission: None,
        v: 1,
        activity_sha256: None,
        channel_id: channel.id.clone(),
        record_id: channel.pointer.record_id.clone(),
        event_id: "msg-1".parse().unwrap(),
        partition_key: "msg-1".into(),
        conversation_id: "conversation-1".parse().unwrap(),
        expires_at: i64::MAX,
        reply: ReplyAddress::None,
        consumer: None,
        lineage: None,
    };
    let (receipt, received) = oneshot::channel();
    let command = DeliveryCommand::Reply {
        trace,
        channel: Arc::new(channel),
        event,
        message: OutboundMessage {
            whatsapp_template: None,
            structured_content: None,
            reply_with_received_sticker: false,
            clear_native_attachments: false,
            native_media_update: None,
            native_attachments: Vec::new(),
            thread_reply: false,
            text: Some(text.into()),
            blocks: vec![],
            reply_to: None,
        },
        source: ReplySource::Tool,
        receipt,
    };
    (command, received)
}

/// The handed-back command is the refused one, with its trace and
/// payload, and its receipt sender is still usable.
fn assert_handed_back(refusal: Refusal, reason: Refused, span: &tracing::Span, text: &str) {
    assert_eq!(refusal.reason, reason);
    let DeliveryCommand::Reply {
        trace,
        message,
        receipt,
        ..
    } = *refusal.command
    else {
        panic!("a different command was handed back");
    };
    assert!(span.id().is_some());
    assert_eq!(trace.id(), span.id());
    assert_eq!(message.text.as_deref(), Some(text));
    receipt
        .send(IntentReceipt {
            message_parts: vec![],
            message_ref: None,
            rendering: RenderingReport {
                outcome: RenderingOutcome::Unsupported,
                blocks: vec![],
            },
            delivery: DeliveryOutcome::Rejected {
                reason: "delivery_capacity".into(),
            },
        })
        .expect("the receipt sender was dropped with the refusal");
}

/// A subscriber that gives every span an id, so a trace can be compared.
fn traced() -> tracing::subscriber::DefaultGuard {
    tracing::subscriber::set_default(tracing_subscriber::fmt().finish())
}

#[tokio::test]
async fn a_full_queue_hands_the_command_back_with_its_receipt() {
    let _traced = traced();
    let (inbound, mut queued) = mpsc::channel(1);
    let scheduler = ShardedScheduler::new(inbound);
    let (first, _first_receipt) = reply("first", tracing::Span::none());
    assert!(scheduler.try_submit(first).is_ok());
    let span = tracing::info_span!("refused");
    let (second, received) = reply("second", span.clone());
    assert_handed_back(
        scheduler.try_submit(second).unwrap_err(),
        Refused::Capacity,
        &span,
        "second",
    );
    assert!(received.await.is_ok());
    assert!(queued.recv().await.is_some());
    let (third, _) = reply("third", tracing::Span::none());
    assert!(scheduler.preflight(&third).is_none());
}

#[tokio::test]
async fn a_closed_queue_hands_the_command_back_and_refuses_submissions() {
    let _traced = traced();
    let (inbound, queued) = mpsc::channel(4);
    drop(queued);
    let scheduler = ShardedScheduler::new(inbound);
    let span = tracing::info_span!("refused");
    let (command, received) = reply("late", span.clone());
    assert_handed_back(
        scheduler.try_submit(command).unwrap_err(),
        Refused::Closed,
        &span,
        "late",
    );
    assert!(received.await.is_ok());
    let (streamed, _) = reply("streamed", tracing::Span::none());
    assert_eq!(scheduler.submit(streamed).await, Err(Refused::Closed));
}

#[tokio::test]
async fn submit_waits_for_room_in_the_queue() {
    let (inbound, mut queued) = mpsc::channel(1);
    let scheduler = Arc::new(ShardedScheduler::new(inbound));
    let (first, _) = reply("first", tracing::Span::none());
    scheduler.submit(first).await.unwrap();
    let (second, _second_receipt) = reply("second", tracing::Span::none());
    let waiting = {
        let scheduler = scheduler.clone();
        tokio::spawn(async move { scheduler.submit(second).await })
    };
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    assert!(queued.recv().await.is_some());
    assert_eq!(waiting.await.unwrap(), Ok(()));
}
#[tokio::test]
async fn production_scheduler_records_one_submission_per_attempt() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _local = metrics::set_default_local_recorder(&recorder);
    let (scheduler, mut queued) = ShardedScheduler::channel(1);
    let (first, _) = reply("first", tracing::Span::none());
    scheduler.submit(first).await.unwrap();
    let (second, _) = reply("second", tracing::Span::none());
    assert_eq!(
        scheduler.try_submit(second).unwrap_err().reason,
        Refused::Capacity
    );
    assert!(queued.recv().await.is_some());
    let (third, _) = reply("third", tracing::Span::none());
    scheduler.try_submit(third).unwrap();
    drop(queued);
    let text = handle.render();
    for (outcome, count) in [("accepted", 2), ("full", 1)] {
        assert!(
            text.lines().any(
                |line| line.starts_with("cmaeg_delivery_queue_submissions_total{")
                    && line.contains("stage=\"inbound\"")
                    && line.contains(&format!("outcome=\"{outcome}\""))
                    && line.ends_with(&format!(" {count}"))
            ),
            "{text}"
        );
    }
    assert!(text.contains("cmaeg_delivery_queue_depth{stage=\"inbound\"} 0"));
}
