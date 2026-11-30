use super::{message, setup, Duration};
use crate::{
    delivery::{
        intents::{DeliveryCommand, ReplySource, TypingOutcome},
        queue, worker,
    },
    ingress::launch::LaunchRequest,
    turns::{outcomes::TurnOutcome, TurnTracker},
    DeliveryConfig,
};
use cmaeg_core::{
    activity::Activity,
    ids::IdempotencyKey,
    seal::{EventRef, MessageRefPayload},
};
use std::sync::Arc;
use tokio::{
    sync::oneshot,
    time::{sleep, Instant},
};

fn counter(handle: &metrics_exporter_prometheus::PrometheusHandle, name: &str) -> u64 {
    handle
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_default()
}

#[tokio::test(start_paused = true)]
async fn empty_shard_parks_only_when_idle_wait_is_enabled() {
    for idle_wait_enabled in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _recording = metrics::set_default_local_recorder(&recorder);
        let (sender, _, _, _) = setup();
        let (tx, rx) = queue::channel(1, Arc::default());
        let task = tokio::spawn(worker::run(
            rx,
            Arc::new(sender),
            DeliveryConfig::default(),
            TurnTracker::new(Default::default()),
            idle_wait_enabled,
        ));

        tokio::time::sleep(Duration::from_millis(201)).await;
        let empty_ticks = counter(
            &metrics,
            &format!("{}{{state=\"empty\"}}", worker::TIMER_TICKS),
        );
        if idle_wait_enabled {
            assert_eq!(empty_ticks, 0, "empty worker ran its delivery timer");
        } else {
            assert_eq!(empty_ticks, 5, "legacy timer ticks from 0 to 200 ms");
        }

        drop(tx);
        tokio::time::timeout(Duration::from_millis(1), task)
            .await
            .expect("closing the channel must wake the worker")
            .unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn stateless_commands_wake_the_shard_without_arming_a_timer() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let (sender, transport, channel, event) = setup();
    let (tx, rx) = queue::channel(3, Arc::default());
    let task = tokio::spawn(worker::run(
        rx,
        Arc::new(sender),
        DeliveryConfig::default(),
        TurnTracker::new(Default::default()),
        true,
    ));
    sleep(Duration::from_secs(1)).await;
    let (receipt, cancelled) = oneshot::channel();
    drop(cancelled);
    tx.send(DeliveryCommand::Reply {
        trace: tracing::Span::none(),
        channel: channel.clone(),
        event: event.clone(),
        message: message("cancelled".into()),
        source: ReplySource::Tool,
        receipt,
    })
    .await
    .unwrap();
    let (receipt, updated) = oneshot::channel();
    let message_ref: MessageRefPayload = serde_json::from_value(serde_json::json!({
        "channel_id": event.channel_id,
        "event_id": event.event_id,
        "platform_message_id": "fixture-message",
        "route_id": "route-1"
    }))
    .unwrap();
    tx.send(DeliveryCommand::Update {
        trace: tracing::Span::none(),
        channel: channel.clone(),
        message_ref,
        message: message("edit".into()),
        receipt,
    })
    .await
    .unwrap();
    let (receipt, typed) = oneshot::channel();
    tx.send(DeliveryCommand::Typing {
        trace: tracing::Span::none(),
        channel,
        event,
        receipt,
    })
    .await
    .unwrap();

    let submitted = Instant::now();
    assert!(updated.await.is_ok());
    assert_eq!(typed.await.unwrap().outcome, TypingOutcome::Unsupported);
    assert_eq!(submitted.elapsed(), Duration::ZERO);
    sleep(Duration::from_secs(1)).await;
    assert!(transport.0.lock().unwrap().is_empty());
    assert_eq!(counter(&metrics, worker::IDLE_ENTERS), 4);
    assert_eq!(counter(&metrics, worker::IDLE_WAKES), 3);
    assert_eq!(
        counter(
            &metrics,
            &format!("{}{{state=\"active\"}}", worker::TIMER_TICKS)
        ),
        0
    );
    assert_eq!(
        counter(
            &metrics,
            &format!("{}{{state=\"empty\"}}", worker::TIMER_TICKS)
        ),
        0
    );
    drop(tx);
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn accepted_stream_restarts_ack_and_heartbeat_then_parks_after_retention() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let (sender, transport, mut channel, event) = setup();
    let definition = &mut Arc::get_mut(&mut channel).unwrap().definition;
    definition.reply.ack_after_ms = 50;
    definition.reply.auto_final = false;
    definition.secrets.channel_key = Some(cmaeg_core::channel::Secret::new("timing-fixture"));
    let mut activity: Activity = serde_json::from_str(include_str!(
        "../../../../cmaeg-core/tests/fixtures/activity.json"
    ))
    .unwrap();
    activity.event_id = event.event_id.clone();
    let turn = Arc::new(LaunchRequest {
        channel,
        idempotency_key: IdempotencyKey::from_event(&activity.event_id),
        activity,
        conversation_id: event.conversation_id.clone(),
        event_ref: EventRef::seal(&event, &sender.keys).unwrap(),
        received_at: std::time::Instant::now(),
        trace: tracing::Span::none(),
        timing: None,
        consumer: None,
    });
    let command = |outcome| DeliveryCommand::StreamOutcome {
        turn: turn.clone(),
        outcome,
        accepted_deadline: None,
        answer_response_id: None,
        recovery: None,
    };
    let (tx, rx) = queue::channel(1, Arc::default());
    let task = tokio::spawn(worker::run(
        rx,
        Arc::new(sender),
        DeliveryConfig::default(),
        TurnTracker::new(Default::default()),
        true,
    ));
    sleep(Duration::from_secs(1)).await;
    tx.send(command(TurnOutcome::Accepted {
        thread_reply: false,
        response_id: "fixture-response".into(),
    }))
    .await
    .unwrap();

    sleep(Duration::from_millis(49)).await;
    assert!(transport.0.lock().unwrap().is_empty());
    sleep(Duration::from_millis(2)).await;
    assert_eq!(transport.0.lock().unwrap().len(), 1);
    sleep(Duration::from_secs(59)).await;
    assert_eq!(transport.0.lock().unwrap().len(), 1);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(transport.0.lock().unwrap().len(), 2);
    sleep(Duration::from_secs(5 * 60 + 1)).await;
    assert_eq!(transport.0.lock().unwrap().len(), 6);
    assert_eq!(counter(&metrics, worker::TIMER_SENDS), 6);

    tx.send(command(TurnOutcome::Completed { final_text: None }))
        .await
        .unwrap();
    sleep(Duration::from_secs(29)).await;
    assert_eq!(counter(&metrics, worker::IDLE_ENTERS), 1);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(counter(&metrics, worker::IDLE_ENTERS), 2);
    let name = format!("{}{{state=\"active\"}}", worker::TIMER_TICKS);
    let active_ticks = counter(&metrics, &name);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(counter(&metrics, &name), active_ticks);
    assert_eq!(
        counter(
            &metrics,
            &format!("{}{{state=\"empty\"}}", worker::TIMER_TICKS)
        ),
        0
    );
    drop(tx);
    task.await.unwrap();
}
